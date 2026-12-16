pub mod media_decode;
pub use media_decode::*;

use local_flow_core::{LocalFlowError, NotetakerCaptureSource, Result};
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

/// Cloneable sample pusher so Android `AudioRecord` JNI streams can feed `RecordingSession`.
#[derive(Clone)]
pub struct AudioSamplePusher {
    samples_16k: Arc<Mutex<Vec<f32>>>,
    latest_levels: Arc<Mutex<Vec<f32>>>,
    stop_flag: Arc<AtomicBool>,
}

impl AudioSamplePusher {
    pub fn push_mono_16k(&self, samples: &[f32]) {
        if self.stop_flag.load(Ordering::Relaxed) || samples.is_empty() {
            return;
        }
        if let Ok(mut lv) = self.latest_levels.lock() {
            *lv = compute_waveform_bands(samples, 16);
        }
        if let Ok(mut buf) = self.samples_16k.lock() {
            buf.extend_from_slice(samples);
        }
    }
}

impl Drop for RecordingSession {
    fn drop(&mut self) {
        self.stop_flag.store(true, Ordering::Relaxed);
    }
}

impl RecordingSession {
    /// Start capturing microphone audio (resampled to 16 kHz mono f32).
    pub fn start(device_id: Option<&str>) -> Result<Self> {
        Self::start_with_source(device_id, NotetakerCaptureSource::MicOnly)
    }

    /// Start capturing audio according to the selected source (`MicOnly`, `SystemOnly`, or `MicAndSystem`).
    pub fn start_with_source(
        device_id: Option<&str>,
        source: NotetakerCaptureSource,
    ) -> Result<Self> {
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

                let mic_q = Arc::new(Mutex::new(Vec::<f32>::with_capacity(8192)));
                let sys_q = Arc::new(Mutex::new(Vec::<f32>::with_capacity(8192)));
                let mut _mic_stream: Option<cpal::Stream> = None;
                let mut _sys_stream: Option<cpal::Stream> = None;

                if matches!(
                    source,
                    NotetakerCaptureSource::MicOnly | NotetakerCaptureSource::MicAndSystem
                ) {
                    let device = match dev_opt.as_deref() {
                        Some(id) if !id.is_empty() && id != "default" => host
                            .input_devices()
                            .ok()
                            .and_then(|mut ds| ds.find(|d| d.name().ok().as_deref() == Some(id)))
                            .or_else(|| host.default_input_device()),
                        _ => host.default_input_device(),
                    };

                    if let Some(device) = device {
                        match open_converted_input_stream(&device, Arc::clone(&mic_q), false) {
                            Ok(s) => {
                                if let Err(e) = s.play() {
                                    if matches!(source, NotetakerCaptureSource::MicOnly) {
                                        let _ =
                                            init_tx.send(Err(LocalFlowError::Audio(e.to_string())));
                                        return;
                                    }
                                    tracing::warn!("mic stream play error: {e}");
                                } else {
                                    _mic_stream = Some(s);
                                }
                            }
                            Err(e) => {
                                if matches!(source, NotetakerCaptureSource::MicOnly) {
                                    let _ = init_tx.send(Err(e));
                                    return;
                                }
                                tracing::warn!("mic stream open error: {e}");
                            }
                        }
                    } else if matches!(source, NotetakerCaptureSource::MicOnly) {
                        let _ = init_tx.send(Err(LocalFlowError::Audio(
                            "No microphone input device found".to_string(),
                        )));
                        return;
                    }
                }

                if matches!(
                    source,
                    NotetakerCaptureSource::SystemOnly | NotetakerCaptureSource::MicAndSystem
                ) {
                    match open_system_loopback_stream(&host, Arc::clone(&sys_q)) {
                        Ok(s) => {
                            if let Err(e) = s.play() {
                                tracing::warn!("system loopback play error: {e}");
                                if matches!(source, NotetakerCaptureSource::SystemOnly) {
                                    let _ = init_tx.send(Err(LocalFlowError::Audio(format!(
                                        "Failed to start system audio loopback: {e}"
                                    ))));
                                    return;
                                }
                            } else {
                                _sys_stream = Some(s);
                            }
                        }
                        Err(e) => {
                            tracing::warn!("system loopback unavailable: {e}");
                            if matches!(source, NotetakerCaptureSource::SystemOnly) {
                                let _ = init_tx.send(Err(e));
                                return;
                            }
                        }
                    }
                }

                if _mic_stream.is_none() && _sys_stream.is_none() {
                    let _ = init_tx.send(Err(LocalFlowError::Audio(
                        "Neither microphone nor system loopback stream could be opened."
                            .to_string(),
                    )));
                    return;
                }

                let _ = init_tx.send(Ok(()));

                let started = std::time::Instant::now();
                let mut total_written: usize = 0;

                while !stop_clone.load(Ordering::Relaxed) {
                    std::thread::sleep(std::time::Duration::from_millis(25));

                    let mic_chunk = mic_q
                        .lock()
                        .map(|mut g| std::mem::take(&mut *g))
                        .unwrap_or_default();
                    let sys_chunk = sys_q
                        .lock()
                        .map(|mut g| std::mem::take(&mut *g))
                        .unwrap_or_default();

                    let mut mixed = match source {
                        NotetakerCaptureSource::MicOnly => mic_chunk,
                        NotetakerCaptureSource::SystemOnly => {
                            if !sys_chunk.is_empty() {
                                sys_chunk
                            } else {
                                // Keep timeline continuous when output audio pauses
                                let target = (started.elapsed().as_secs_f64() * 16_000.0) as usize;
                                let gap = target.saturating_sub(total_written).min(480);
                                vec![0.0_f32; gap]
                            }
                        }
                        NotetakerCaptureSource::MicAndSystem => {
                            mix_mic_and_system(&mic_chunk, &sys_chunk)
                        }
                    };

                    if !mixed.is_empty() {
                        total_written += mixed.len();
                        let bands = compute_waveform_bands(&mixed, 16);
                        if let Ok(mut lv) = lvl_clone.lock() {
                            if lv.len() == bands.len() {
                                for (prev, next) in lv.iter_mut().zip(bands.iter()) {
                                    // Fast attack, smooth decay so the live waveform feels fluid.
                                    if *next >= *prev {
                                        *prev = *prev * 0.25 + *next * 0.75;
                                    } else {
                                        *prev = *prev * 0.68 + *next * 0.32;
                                    }
                                }
                            } else {
                                *lv = bands;
                            }
                        }
                        if let Ok(mut buf) = buf_clone.lock() {
                            buf.append(&mut mixed);
                        }
                    }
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

    /// Lightweight cloneable handle for streaming 16 kHz mono PCM from Android JNI.
    pub fn pusher(&self) -> AudioSamplePusher {
        AudioSamplePusher {
            samples_16k: Arc::clone(&self.samples_16k),
            latest_levels: Arc::clone(&self.latest_levels),
            stop_flag: Arc::clone(&self.stop_flag),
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

/// Compute normalized 0.0..=1.0 vertical bar levels for the Flow Bar & Hub waveform.
///
/// Uses perceptual sqrt-compression so typical laptop/headset microphones produce clear,
/// energetic animation without clipping loud speech.
pub fn compute_waveform_bands(samples: &[f32], bands: usize) -> Vec<f32> {
    if samples.is_empty() || bands == 0 {
        return vec![0.10; bands];
    }
    let chunk = (samples.len() / bands).max(1);
    let mut raw = Vec::with_capacity(bands);
    let mid = (bands.saturating_sub(1)) as f32 / 2.0;
    for b in 0..bands {
        let start = b * chunk;
        let end = ((b + 1) * chunk).min(samples.len());
        if start >= samples.len() {
            raw.push(0.10);
            continue;
        }
        let slice = &samples[start..end];
        let rms = (slice.iter().map(|s| s * s).sum::<f32>() / slice.len() as f32).sqrt();
        // Perceptual boost: quiet 0.008 RMS -> ~0.47, normal 0.025 RMS -> ~0.84.
        let dist = ((b as f32) - mid).abs() / mid.max(1.0);
        let center_gain = 1.0 - dist * 0.26;
        let scaled = ((rms * 28.0).sqrt() * center_gain).clamp(0.10, 1.0);
        raw.push(scaled);
    }
    // Gentle 3-tap spatial smoothing so neighboring EQ bars flow organically.
    let mut out = Vec::with_capacity(bands);
    for i in 0..bands {
        let l = i
            .checked_sub(1)
            .and_then(|k| raw.get(k))
            .copied()
            .unwrap_or(raw[i]);
        let r = raw.get(i + 1).copied().unwrap_or(raw[i]);
        out.push((l * 0.2 + raw[i] * 0.6 + r * 0.2).clamp(0.10, 1.0));
    }
    out
}

/// Strip leading & trailing dead silence from 16 kHz dictation audio while preserving a 160ms margin
/// so first/last phonemes aren't clipped. Cuts Whisper compute time and prevents silence hallucinations.
pub fn trim_silence_16k(samples_16k: &[f32]) -> Vec<f32> {
    if samples_16k.len() <= 16_000 {
        return samples_16k.to_vec();
    }
    let frame = 320; // 20 ms
    let pad = 2_560; // 160 ms safety margin
    let mut first_voiced: Option<usize> = None;
    let mut last_voiced: Option<usize> = None;
    for (idx, chunk) in samples_16k.chunks(frame).enumerate() {
        let rms = (chunk.iter().map(|s| s * s).sum::<f32>() / chunk.len() as f32).sqrt();
        if rms > 0.0045 {
            if first_voiced.is_none() {
                first_voiced = Some(idx * frame);
            }
            last_voiced = Some((idx * frame + chunk.len()).min(samples_16k.len()));
        }
    }
    match (first_voiced, last_voiced) {
        (Some(s), Some(e)) if e > s => {
            let start = s.saturating_sub(pad);
            let end = (e + pad).min(samples_16k.len());
            samples_16k[start..end].to_vec()
        }
        _ => samples_16k.to_vec(),
    }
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

/// Mix microphone and system loopback 16 kHz mono slices with soft-knee limiting.
pub fn mix_mic_and_system(mic: &[f32], sys: &[f32]) -> Vec<f32> {
    if mic.is_empty() {
        return sys.to_vec();
    }
    if sys.is_empty() {
        return mic.to_vec();
    }
    let len = mic.len().max(sys.len());
    let mut out = Vec::with_capacity(len);
    for i in 0..len {
        let m = mic.get(i).copied().unwrap_or(0.0);
        let s = sys.get(i).copied().unwrap_or(0.0);
        let sum = m + s;
        // Soft limiter preserves dynamic speech without hard digital clipping
        let limited = if sum.abs() > 0.92 { sum.tanh() } else { sum };
        out.push(limited.clamp(-0.99, 0.99));
    }
    out
}

fn open_system_loopback_stream(
    host: &cpal::Host,
    sink: Arc<Mutex<Vec<f32>>>,
) -> Result<cpal::Stream> {
    #[cfg(target_os = "android")]
    {
        let _ = (host, sink);
        return Err(LocalFlowError::Audio(
            "Live Android system audio capture requires MediaProjection; use Import Video/Audio to transcribe videos on Android.".into(),
        ));
    }

    #[cfg(not(target_os = "android"))]
    {
        use cpal::traits::{DeviceTrait, HostTrait};
        if let Some(out_dev) = host.default_output_device() {
            if let Ok(stream) = open_converted_input_stream(&out_dev, Arc::clone(&sink), true) {
                return Ok(stream);
            }
        }

        // Fallback on Linux/Windows: look for PulseAudio/PipeWire `.monitor` or Stereo Mix input devices.
        if let Ok(devs) = host.input_devices() {
            for dev in devs {
                if let Ok(name) = dev.name() {
                    let low = name.to_lowercase();
                    if low.contains("monitor")
                        || low.contains("stereo mix")
                        || low.contains("loopback")
                        || low.contains("what u hear")
                    {
                        if let Ok(stream) =
                            open_converted_input_stream(&dev, Arc::clone(&sink), false)
                        {
                            return Ok(stream);
                        }
                    }
                }
            }
        }

        Err(LocalFlowError::Audio(
            "No system audio loopback device found. Try playing audio first or switch source to Mic Only.".into(),
        ))
    }
}

fn open_converted_input_stream(
    device: &cpal::Device,
    sink: Arc<Mutex<Vec<f32>>>,
    is_output_loopback: bool,
) -> Result<cpal::Stream> {
    use cpal::traits::DeviceTrait;

    let supported = if is_output_loopback {
        device
            .default_output_config()
            .or_else(|_| device.default_input_config())
    } else {
        device.default_input_config()
    }
    .map_err(|e| LocalFlowError::Audio(e.to_string()))?;

    let src_rate = supported.sample_rate().0;
    let channels = supported.channels() as usize;
    let sample_format = supported.sample_format();
    let config: cpal::StreamConfig = supported.into();

    let push_f32 = move |f32_data: &[f32]| {
        let mono = downmix_and_resample_16k(f32_data, channels, src_rate);
        if !mono.is_empty() {
            if let Ok(mut buf) = sink.lock() {
                buf.extend_from_slice(&mono);
            }
        }
    };

    let err_fn = |err| {
        tracing::warn!("cpal capture callback error: {err}");
    };

    let stream = match sample_format {
        cpal::SampleFormat::F32 => {
            device.build_input_stream(&config, move |data: &[f32], _| push_f32(data), err_fn, None)
        }
        cpal::SampleFormat::I16 => device.build_input_stream(
            &config,
            move |data: &[i16], _| {
                let converted: Vec<f32> =
                    data.iter().map(|&s| s as f32 / i16::MAX as f32).collect();
                push_f32(&converted);
            },
            err_fn,
            None,
        ),
        cpal::SampleFormat::U16 => device.build_input_stream(
            &config,
            move |data: &[u16], _| {
                let converted: Vec<f32> =
                    data.iter().map(|&s| (s as f32 / 32768.0) - 1.0).collect();
                push_f32(&converted);
            },
            err_fn,
            None,
        ),
        other => {
            return Err(LocalFlowError::Audio(format!(
                "Unsupported audio sample format: {other:?}"
            )));
        }
    }
    .map_err(|e| LocalFlowError::Audio(e.to_string()))?;

    Ok(stream)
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

    #[test]
    fn mixes_mic_and_system_with_soft_limit() {
        let mic = vec![0.6_f32; 8];
        let sys = vec![0.6_f32; 4];
        let mixed = mix_mic_and_system(&mic, &sys);
        assert_eq!(mixed.len(), 8);
        assert!(mixed[0] < 0.99 && mixed[0] > 0.7);
        assert!((mixed[6] - 0.6).abs() < 1e-5);
    }

    #[test]
    fn decodes_wav_bytes_via_symphonia() {
        let src = vec![0.25_f32; 16_000];
        let wav = encode_wav_16k(&src).unwrap();
        let decoded = decode_media_bytes_to_mono_16k("clip.wav", &wav).unwrap();
        assert_eq!(decoded.backend, "symphonia-rust");
        assert!(decoded.samples_16k.len() >= 15_900);
    }

    #[test]
    fn boosts_quiet_mic_waveform_and_trims_silence() {
        let quiet_speech = vec![0.01_f32; 1_600];
        let bands = compute_waveform_bands(&quiet_speech, 16);
        assert_eq!(bands.len(), 16);
        assert!(
            bands[7] > 0.35,
            "quiet speech should animate visibly: {}",
            bands[7]
        );

        let mut clip = vec![0.0_f32; 16_000]; // 1s leading silence
        clip.extend(vec![0.08_f32; 8_000]); // 0.5s speech
        clip.extend(vec![0.0_f32; 16_000]); // 1s trailing silence
        let trimmed = trim_silence_16k(&clip);
        assert!(trimmed.len() < 16_000);
        assert!(trimmed.len() >= 8_000);
    }
}
