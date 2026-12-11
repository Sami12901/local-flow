use local_flow_core::{LocalFlowError, Result};
use serde::{Deserialize, Serialize};
use std::io::Cursor;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

/// Sound cue kinds matching Wispr Flow's tactile audio feedback.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChimeKind {
    DictationStart,
    DictationStop,
    Paste,
    Error,
    Achievement,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AudioInputDevice {
    pub id: String,
    pub name: String,
    pub is_default: bool,
}

/// Enumerate available microphone input devices via `cpal`.
pub fn list_input_devices() -> Vec<AudioInputDevice> {
    use cpal::traits::{DeviceTrait, HostTrait};
    let host = cpal::default_host();
    let default_name = host.default_input_device().and_then(|d| d.name().ok());

    let mut out = vec![AudioInputDevice {
        id: "default".to_string(),
        name: format!(
            "Auto-detect ({})",
            default_name.as_deref().unwrap_or("System Default")
        ),
        is_default: true,
    }];

    if let Ok(devices) = host.input_devices() {
        for dev in devices {
            if let Ok(name) = dev.name() {
                out.push(AudioInputDevice {
                    id: name.clone(),
                    name,
                    is_default: false,
                });
            }
        }
    }
    out
}

/// Active microphone recording session buffering 16 kHz mono f32 samples.
/// Owns a background capture thread so `RecordingSession` is `Send + Sync` across all platforms.
pub struct RecordingSession {
    samples_16k: Arc<Mutex<Vec<f32>>>,
    latest_levels: Arc<Mutex<Vec<f32>>>,
    stop_flag: Arc<AtomicBool>,
}

impl Drop for RecordingSession {
    fn drop(&mut self) {
        self.stop_flag.store(true, Ordering::Relaxed);
    }
}

impl RecordingSession {
    /// Start capturing microphone audio (resampled to 16 kHz mono f32).
    pub fn start(device_id: Option<&str>) -> Result<Self> {
        let samples_16k = Arc::new(Mutex::new(Vec::<f32>::with_capacity(16_000 * 30)));
        let latest_levels = Arc::new(Mutex::new(vec![0.05_f32; 16]));
        let stop_flag = Arc::new(AtomicBool::new(false));

        let dev_opt = device_id.map(str::to_string);
        let buf_clone = Arc::clone(&samples_16k);
        let lvl_clone = Arc::clone(&latest_levels);
        let stop_clone = Arc::clone(&stop_flag);
        let (init_tx, init_rx) = std::sync::mpsc::sync_channel::<Result<()>>(1);

        std::thread::Builder::new()
            .name("local-flow-audio-capture".to_string())
            .spawn(move || {
                use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
                let host = cpal::default_host();
                let device = match dev_opt.as_deref() {
                    Some(id) if !id.is_empty() && id != "default" => host
                        .input_devices()
                        .ok()
                        .and_then(|mut ds| ds.find(|d| d.name().ok().as_deref() == Some(id)))
                        .or_else(|| host.default_input_device()),
                    _ => host.default_input_device(),
                };
                let Some(device) = device else {
                    let _ = init_tx.send(Err(LocalFlowError::Audio(
                        "No microphone input device found".to_string(),
                    )));
                    return;
                };

                let supported = match device.default_input_config() {
                    Ok(c) => c,
                    Err(e) => {
                        let _ = init_tx.send(Err(LocalFlowError::Audio(e.to_string())));
                        return;
                    }
                };
                let src_rate = supported.sample_rate().0;
                let channels = supported.channels() as usize;
                let config: cpal::StreamConfig = supported.into();

                let stream = match device.build_input_stream(
                    &config,
                    move |data: &[f32], _| {
                        let mono = downmix_and_resample_16k(data, channels, src_rate);
                        if !mono.is_empty() {
                            let bands = compute_waveform_bands(&mono, 16);
                            if let Ok(mut lv) = lvl_clone.lock() {
                                *lv = bands;
                            }
                            if let Ok(mut buf) = buf_clone.lock() {
                                buf.extend_from_slice(&mono);
                            }
                        }
                    },
                    move |err| {
                        tracing::warn!("cpal input stream error: {err}");
                    },
                    None,
                ) {
                    Ok(s) => s,
                    Err(e) => {
                        let _ = init_tx.send(Err(LocalFlowError::Audio(e.to_string())));
                        return;
                    }
                };

                if let Err(e) = stream.play() {
                    let _ = init_tx.send(Err(LocalFlowError::Audio(e.to_string())));
                    return;
                }
                let _ = init_tx.send(Ok(()));

                while !stop_clone.load(Ordering::Relaxed) {
                    std::thread::sleep(std::time::Duration::from_millis(25));
                }
            })
            .map_err(|e| LocalFlowError::Audio(e.to_string()))?;

        init_rx
            .recv()
            .map_err(|e| LocalFlowError::Audio(e.to_string()))??;

        Ok(Self {
            samples_16k,
            latest_levels,
            stop_flag,
        })
    }

    /// Create a software-pushed recording session (used on Android JNI or tests).
    pub fn new_manual_buffer() -> Self {
        Self {
            samples_16k: Arc::new(Mutex::new(Vec::new())),
            latest_levels: Arc::new(Mutex::new(vec![0.05_f32; 16])),
            stop_flag: Arc::new(AtomicBool::new(false)),
        }
    }

    pub fn push_mono_16k(&self, samples: &[f32]) {
        if let Ok(mut lv) = self.latest_levels.lock() {
            *lv = compute_waveform_bands(samples, 16);
        }
        if let Ok(mut buf) = self.samples_16k.lock() {
            buf.extend_from_slice(samples);
        }
    }

    pub fn current_levels(&self) -> Vec<f32> {
        self.latest_levels
            .lock()
            .map(|g| g.clone())
            .unwrap_or_else(|_| vec![0.05; 16])
    }

    pub fn duration_secs(&self) -> f64 {
        self.samples_16k
            .lock()
            .map(|g| g.len() as f64 / 16_000.0)
            .unwrap_or(0.0)
    }

    pub fn snapshot_samples(&self) -> Vec<f32> {
        self.samples_16k
            .lock()
            .map(|g| g.clone())
            .unwrap_or_default()
    }

    pub fn stop_and_take_samples(self) -> Vec<f32> {
        self.stop_flag.store(true, Ordering::Relaxed);
        self.samples_16k
            .lock()
            .map(|mut g| std::mem::take(&mut *g))
            .unwrap_or_default()
    }
}

/// Downmix interleaved multi-channel PCM to mono and resample linearly to 16 kHz.
pub fn downmix_and_resample_16k(interleaved: &[f32], channels: usize, src_rate: u32) -> Vec<f32> {
    if interleaved.is_empty() || channels == 0 || src_rate == 0 {
        return Vec::new();
    }
    let frame_count = interleaved.len() / channels;
    let mut mono = Vec::with_capacity(frame_count);
    for frame in interleaved.chunks_exact(channels) {
        let sum: f32 = frame.iter().copied().sum();
        mono.push(sum / channels as f32);
    }

    if src_rate == 16_000 {
        return mono;
    }

    let ratio = src_rate as f64 / 16_000.0;
    let out_len = ((mono.len() as f64) / ratio).floor() as usize;
    let mut out = Vec::with_capacity(out_len);
    for i in 0..out_len {
        let pos = i as f64 * ratio;
        let idx = pos.floor() as usize;
        let frac = (pos - idx as f64) as f32;
        let a = mono.get(idx).copied().unwrap_or(0.0);
        let b = mono.get(idx + 1).copied().unwrap_or(a);
        out.push(a + (b - a) * frac);
    }
    out
}

/// Compute normalized 0.0..=1.0 vertical bar levels for the Flow Bar waveform.
pub fn compute_waveform_bands(samples: &[f32], bands: usize) -> Vec<f32> {
    if samples.is_empty() || bands == 0 {
        return vec![0.05; bands];
    }
    let chunk = (samples.len() / bands).max(1);
    let mut out = Vec::with_capacity(bands);
    for b in 0..bands {
        let start = b * chunk;
        let end = ((b + 1) * chunk).min(samples.len());
        if start >= samples.len() {
            out.push(0.08);
            continue;
        }
        let slice = &samples[start..end];
        let rms = (slice.iter().map(|s| s * s).sum::<f32>() / slice.len() as f32).sqrt();
        // Boost quiet/whispered speech smoothly into visible bar range.
        let scaled = (rms * 7.5).clamp(0.06, 1.0);
        out.push(scaled);
    }
    out
}

/// Normalize low-volume / whispered speech before ASR while preventing clipping.
pub fn normalize_whisper_agc(samples: &[f32]) -> Vec<f32> {
    if samples.is_empty() {
        return Vec::new();
    }
    let peak = samples.iter().fold(0.0_f32, |acc, &x| acc.max(x.abs()));
    if peak < 1e-4 {
        return samples.to_vec();
    }
    let target_peak = 0.75_f32;
    let gain = (target_peak / peak).clamp(1.0, 12.0);
    samples
        .iter()
        .map(|&s| (s * gain).clamp(-0.99, 0.99))
        .collect()
}

/// Estimate speech duration using short-term RMS energy threshold.
pub fn estimate_speech_duration_secs(samples_16k: &[f32]) -> f64 {
    let frame = 320; // 20 ms at 16 kHz
    let mut voiced_frames = 0usize;
    for chunk in samples_16k.chunks(frame) {
        let rms = (chunk.iter().map(|s| s * s).sum::<f32>() / chunk.len() as f32).sqrt();
        if rms > 0.006 {
            voiced_frames += 1;
        }
    }
    voiced_frames as f64 * 0.020
}

/// Encode 16 kHz mono f32 audio into PCM16 WAV bytes (for Whisper API / storage / playback).
pub fn encode_wav_16k(samples_16k: &[f32]) -> Result<Vec<u8>> {
    let spec = hound::WavSpec {
        channels: 1,
        sample_rate: 16_000,
        bits_per_sample: 16,
        sample_format: hound::SampleFormat::Int,
    };
    let mut cursor = Cursor::new(Vec::new());
    {
        let mut writer = hound::WavWriter::new(&mut cursor, spec)
            .map_err(|e| LocalFlowError::Audio(e.to_string()))?;
        for &s in samples_16k {
            let clamped = (s.clamp(-1.0, 1.0) * i16::MAX as f32) as i16;
            writer
                .write_sample(clamped)
                .map_err(|e| LocalFlowError::Audio(e.to_string()))?;
        }
        writer
            .finalize()
            .map_err(|e| LocalFlowError::Audio(e.to_string()))?;
    }
    Ok(cursor.into_inner())
}

/// Synthesize clean-room tactile UI chimes in memory (no copyrighted audio assets needed).
pub fn synthesize_chime_wav(kind: ChimeKind) -> Result<Vec<u8>> {
    let sr = 44_100u32;
    let notes: &[(f32, f32)] = match kind {
        ChimeKind::DictationStart => &[(587.33, 0.055), (880.00, 0.085)],
        ChimeKind::DictationStop => &[(880.00, 0.05), (587.33, 0.09)],
        ChimeKind::Paste => &[(659.25, 0.045), (987.77, 0.07)],
        ChimeKind::Error => &[(311.13, 0.09), (233.08, 0.14)],
        ChimeKind::Achievement => &[
            (523.25, 0.07),
            (659.25, 0.07),
            (783.99, 0.07),
            (1046.5, 0.15),
        ],
    };

    let mut samples = Vec::new();
    for &(freq, dur) in notes {
        let len = (sr as f32 * dur) as usize;
        for i in 0..len {
            let t = i as f32 / sr as f32;
            let env = (1.0 - (i as f32 / len as f32)).powf(1.4);
            let s = (2.0 * std::f32::consts::PI * freq * t).sin() * 0.22 * env;
            samples.push(s);
        }
    }

    let spec = hound::WavSpec {
        channels: 1,
        sample_rate: sr,
        bits_per_sample: 16,
        sample_format: hound::SampleFormat::Int,
    };
    let mut cursor = Cursor::new(Vec::new());
    {
        let mut writer = hound::WavWriter::new(&mut cursor, spec)
            .map_err(|e| LocalFlowError::Audio(e.to_string()))?;
        for s in samples {
            writer
                .write_sample((s.clamp(-1.0, 1.0) * i16::MAX as f32) as i16)
                .map_err(|e| LocalFlowError::Audio(e.to_string()))?;
        }
        writer
            .finalize()
            .map_err(|e| LocalFlowError::Audio(e.to_string()))?;
    }
    Ok(cursor.into_inner())
}

/// Play a clean-room chime asynchronously on a detached thread without blocking dictation.
pub fn play_chime_async(kind: ChimeKind) {
    std::thread::spawn(move || {
        if let Ok(wav) = synthesize_chime_wav(kind) {
            if let Ok((_stream, handle)) = rodio::OutputStream::try_default() {
                if let Ok(sink) = rodio::Sink::try_new(&handle) {
                    if let Ok(src) = rodio::Decoder::new_wav(Cursor::new(wav)) {
                        sink.append(src);
                        sink.sleep_until_end();
                    }
                }
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resamples_48k_stereo_to_16k_mono_and_encodes_wav() {
        let stereo_48k = vec![0.2_f32; 48_000 * 2]; // 1 sec stereo
        let mono_16k = downmix_and_resample_16k(&stereo_48k, 2, 48_000);
        assert_eq!(mono_16k.len(), 16_000);
        let wav = encode_wav_16k(&mono_16k).unwrap();
        assert!(wav.starts_with(b"RIFF"));
    }

    #[test]
    fn synthesizes_all_chimes() {
        for kind in [
            ChimeKind::DictationStart,
            ChimeKind::DictationStop,
            ChimeKind::Paste,
            ChimeKind::Error,
            ChimeKind::Achievement,
        ] {
            let wav = synthesize_chime_wav(kind).unwrap();
            assert!(wav.len() > 1000);
        }
    }
}
