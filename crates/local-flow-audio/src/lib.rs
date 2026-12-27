pub mod media_decode;
pub use media_decode::*;

use local_flow_core::{LocalFlowError, NotetakerCaptureSource, Result};
use serde::{Deserialize, Serialize};
use std::io::Cursor;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};

const TARGET_SAMPLE_RATE: u32 = 16_000;
const VAD_FRAME_SAMPLES: usize = 320; // 20 ms at 16 kHz
const SILENT_MIC_MIN_SAMPLES: usize = 24_000; // 1.5 s at 16 kHz
const SILENT_MIC_PEAK_RMS_THRESHOLD: f32 = 0.0008;
const MAX_SYSTEM_BACKFILL_SAMPLES: usize = 16_000; // 1.0 s safety cap per tick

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
    pub is_virtual: bool,
}

/// Returns `true` when a device name matches known loopback/virtual audio drivers.
pub fn is_virtual_audio_device_name(name: &str) -> bool {
    let low = name.to_ascii_lowercase();
    [
        "monitor",
        "stereo mix",
        "loopback",
        "vb-cable",
        "krisp",
        "blackhole",
        "what u hear",
        "virtual",
        "cable output",
    ]
    .iter()
    .any(|kw| low.contains(kw))
}

/// Resolve the best available input device ID from a user-ordered priority list.
///
/// Priority:
/// 1. First ID in `preferred_ids` present in `devices` (skipping virtual devices when `!include_virtual`).
/// 2. First non-default physical device.
/// 3. The default device (if allowed by `include_virtual`).
/// 4. If `include_virtual`, any available device.
pub fn resolve_preferred_device(
    devices: &[AudioInputDevice],
    preferred_ids: &[String],
    include_virtual: bool,
) -> Option<String> {
    let allowed = |d: &&AudioInputDevice| include_virtual || !d.is_virtual;

    for pref in preferred_ids {
        if let Some(dev) = devices.iter().find(|d| d.id == *pref && allowed(&d)) {
            return Some(dev.id.clone());
        }
    }

    if let Some(dev) = devices.iter().find(|d| !d.is_default && !d.is_virtual) {
        return Some(dev.id.clone());
    }

    if let Some(dev) = devices.iter().find(|d| d.is_default && allowed(&d)) {
        return Some(dev.id.clone());
    }

    if include_virtual {
        return devices.first().map(|d| d.id.clone());
    }

    None
}

/// Enumerate available microphone input devices via `cpal`.
pub fn list_input_devices() -> Vec<AudioInputDevice> {
    use cpal::traits::{DeviceTrait, HostTrait};
    let host = cpal::default_host();
    let default_name = host.default_input_device().and_then(|d| d.name().ok());
    let default_is_virtual = default_name
        .as_deref()
        .map(is_virtual_audio_device_name)
        .unwrap_or(false);

    let mut out = vec![AudioInputDevice {
        id: "default".to_string(),
        name: format!(
            "Auto-detect ({})",
            default_name.as_deref().unwrap_or("System Default")
        ),
        is_default: true,
        is_virtual: default_is_virtual,
    }];

    if let Ok(devices) = host.input_devices() {
        for dev in devices {
            if let Ok(name) = dev.name() {
                let is_virtual = is_virtual_audio_device_name(&name);
                out.push(AudioInputDevice {
                    id: name.clone(),
                    name,
                    is_default: false,
                    is_virtual,
                });
            }
        }
    }
    out
}

fn compute_max_frame_rms(samples: &[f32]) -> f32 {
    if samples.is_empty() {
        return 0.0;
    }
    let mut best = 0.0_f32;
    for chunk in samples.chunks(VAD_FRAME_SAMPLES) {
        let rms = (chunk.iter().map(|s| s * s).sum::<f32>() / chunk.len() as f32).sqrt();
        if rms > best {
            best = rms;
        }
    }
    best
}

fn update_peak_rms(peak_rms_bits: &AtomicU32, samples: &[f32]) {
    let chunk_peak = compute_max_frame_rms(samples);
    if chunk_peak <= 0.0 {
        return;
    }
    let mut current = peak_rms_bits.load(Ordering::Relaxed);
    while chunk_peak > f32::from_bits(current) {
        match peak_rms_bits.compare_exchange_weak(
            current,
            chunk_peak.to_bits(),
            Ordering::Relaxed,
            Ordering::Relaxed,
        ) {
            Ok(_) => break,
            Err(actual) => current = actual,
        }
    }
}

fn smooth_and_update_levels(latest_levels: &Mutex<Vec<f32>>, samples: &[f32]) {
    let bands = compute_waveform_bands(samples, 16);
    if let Ok(mut lv) = latest_levels.lock() {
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
}

/// Active microphone recording session buffering 16 kHz mono f32 samples.
/// Owns a background capture thread so `RecordingSession` is `Send + Sync` across all platforms.
pub struct RecordingSession {
    samples_16k: Arc<Mutex<Vec<f32>>>,
    latest_levels: Arc<Mutex<Vec<f32>>>,
    peak_rms_bits: Arc<AtomicU32>,
    stop_flag: Arc<AtomicBool>,
    capture_thread: Option<std::thread::JoinHandle<()>>,
}

/// Cloneable sample pusher so Android `AudioRecord` JNI streams can feed `RecordingSession`.
#[derive(Clone)]
pub struct AudioSamplePusher {
    samples_16k: Arc<Mutex<Vec<f32>>>,
    latest_levels: Arc<Mutex<Vec<f32>>>,
    peak_rms_bits: Arc<AtomicU32>,
    stop_flag: Arc<AtomicBool>,
}

impl AudioSamplePusher {
    pub fn push_mono_16k(&self, samples: &[f32]) {
        if self.stop_flag.load(Ordering::Acquire) || samples.is_empty() {
            return;
        }
        update_peak_rms(&self.peak_rms_bits, samples);
        smooth_and_update_levels(&self.latest_levels, samples);
        if let Ok(mut buf) = self.samples_16k.lock() {
            buf.extend_from_slice(samples);
        }
    }
}

impl Drop for RecordingSession {
    fn drop(&mut self) {
        self.shutdown_capture_thread();
    }
}

impl RecordingSession {
    fn shutdown_capture_thread(&mut self) {
        self.stop_flag.store(true, Ordering::Release);
        if let Some(handle) = self.capture_thread.take() {
            let _ = handle.join();
        }
    }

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
        let peak_rms_bits = Arc::new(AtomicU32::new(0.0_f32.to_bits()));
        let stop_flag = Arc::new(AtomicBool::new(false));

        let dev_opt = device_id.map(str::to_string);
        let buf_clone = Arc::clone(&samples_16k);
        let lvl_clone = Arc::clone(&latest_levels);
        let peak_clone = Arc::clone(&peak_rms_bits);
        let stop_clone = Arc::clone(&stop_flag);
        let (init_tx, init_rx) = std::sync::mpsc::sync_channel::<Result<()>>(1);

        let handle = std::thread::Builder::new()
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

                let mut clock_anchor = std::time::Instant::now();
                let mut total_written: usize = 0;

                let mut drain_queues = |allow_backfill: bool| {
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
                            } else if allow_backfill {
                                // Track elapsed wall-clock ticks cleanly so scheduling jitter
                                // never drifts the timeline; cap runaway gaps (e.g. OS suspend).
                                let target = (clock_anchor.elapsed().as_secs_f64()
                                    * TARGET_SAMPLE_RATE as f64)
                                    as usize;
                                let raw_gap = target.saturating_sub(total_written);
                                if raw_gap > MAX_SYSTEM_BACKFILL_SAMPLES {
                                    // Reset anchor after long sleep to avoid huge zero allocations.
                                    clock_anchor = std::time::Instant::now();
                                    total_written = 0;
                                    vec![0.0_f32; MAX_SYSTEM_BACKFILL_SAMPLES]
                                } else {
                                    vec![0.0_f32; raw_gap]
                                }
                            } else {
                                Vec::new()
                            }
                        }
                        NotetakerCaptureSource::MicAndSystem => {
                            mix_mic_and_system(&mic_chunk, &sys_chunk)
                        }
                    };

                    if !mixed.is_empty() {
                        total_written = total_written.saturating_add(mixed.len());
                        update_peak_rms(&peak_clone, &mixed);
                        smooth_and_update_levels(&lvl_clone, &mixed);
                        if let Ok(mut buf) = buf_clone.lock() {
                            buf.append(&mut mixed);
                        }
                    }
                };

                while !stop_clone.load(Ordering::Acquire) {
                    std::thread::sleep(std::time::Duration::from_millis(25));
                    drain_queues(true);
                }

                // Drop live streams first so callbacks finish, then flush any tail samples.
                drop(_mic_stream);
                drop(_sys_stream);
                drain_queues(false);
            })
            .map_err(|e| LocalFlowError::Audio(e.to_string()))?;

        match init_rx.recv() {
            Ok(Ok(())) => Ok(Self {
                samples_16k,
                latest_levels,
                peak_rms_bits,
                stop_flag,
                capture_thread: Some(handle),
            }),
            Ok(Err(e)) => {
                let _ = handle.join();
                Err(e)
            }
            Err(e) => {
                let _ = handle.join();
                Err(LocalFlowError::Audio(e.to_string()))
            }
        }
    }

    /// Create a software-pushed recording session (used on Android JNI or tests).
    pub fn new_manual_buffer() -> Self {
        Self {
            samples_16k: Arc::new(Mutex::new(Vec::new())),
            latest_levels: Arc::new(Mutex::new(vec![0.05_f32; 16])),
            peak_rms_bits: Arc::new(AtomicU32::new(0.0_f32.to_bits())),
            stop_flag: Arc::new(AtomicBool::new(false)),
            capture_thread: None,
        }
    }

    /// Lightweight cloneable handle for streaming 16 kHz mono PCM from Android JNI.
    pub fn pusher(&self) -> AudioSamplePusher {
        AudioSamplePusher {
            samples_16k: Arc::clone(&self.samples_16k),
            latest_levels: Arc::clone(&self.latest_levels),
            peak_rms_bits: Arc::clone(&self.peak_rms_bits),
            stop_flag: Arc::clone(&self.stop_flag),
        }
    }

    pub fn push_mono_16k(&self, samples: &[f32]) {
        if self.stop_flag.load(Ordering::Acquire) || samples.is_empty() {
            return;
        }
        update_peak_rms(&self.peak_rms_bits, samples);
        smooth_and_update_levels(&self.latest_levels, samples);
        if let Ok(mut buf) = self.samples_16k.lock() {
            buf.extend_from_slice(samples);
        }
    }

    /// Returns `true` when at least 1.5 s of audio has been captured and the peak
    /// 20 ms frame RMS never exceeded `0.0008` (muted, dead, or wrong mic).
    pub fn is_mic_silent(&self) -> bool {
        let len = self.samples_16k.lock().map(|g| g.len()).unwrap_or(0);
        if len < SILENT_MIC_MIN_SAMPLES {
            return false;
        }
        f32::from_bits(self.peak_rms_bits.load(Ordering::Relaxed)) <= SILENT_MIC_PEAK_RMS_THRESHOLD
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
            .map(|g| g.len() as f64 / TARGET_SAMPLE_RATE as f64)
            .unwrap_or(0.0)
    }

    pub fn snapshot_samples(&self) -> Vec<f32> {
        self.samples_16k
            .lock()
            .map(|g| g.clone())
            .unwrap_or_default()
    }

    /// Current total captured 16 kHz sample count without cloning audio.
    pub fn snapshot_len(&self) -> usize {
        self.samples_16k.lock().map(|g| g.len()).unwrap_or(0)
    }

    /// Non-destructive slice reader for background pause-chunked ASR (`[start..end)`).
    pub fn read_samples_range(&self, start: usize, end: usize) -> Vec<f32> {
        self.samples_16k
            .lock()
            .map(|g| {
                let s = start.min(g.len());
                let e = end.clamp(s, g.len());
                g[s..e].to_vec()
            })
            .unwrap_or_default()
    }

    /// Computes RMS of the trailing `tail_samples` window (`16_000 Hz`) for live pause detection.
    pub fn tail_rms(&self, tail_samples: usize) -> Option<(usize, f32)> {
        self.samples_16k.lock().ok().and_then(|g| {
            let len = g.len();
            if len < tail_samples || tail_samples == 0 {
                return None;
            }
            let slice = &g[len - tail_samples..];
            let rms = (slice.iter().map(|s| s * s).sum::<f32>() / slice.len() as f32).sqrt();
            Some((len, rms))
        })
    }

    pub fn stop_and_take_samples(mut self) -> Vec<f32> {
        self.shutdown_capture_thread();
        self.samples_16k
            .lock()
            .map(|mut g| std::mem::take(&mut *g))
            .unwrap_or_default()
    }
}

/// Persistent Hann-windowed sinc anti-aliasing resampler targeting 16 kHz mono output.
///
/// Preserves fractional sample phase and tail history across callback chunks so Bengali
/// aspirates (`ক/খ`, `গ/ঘ`, `ট/ঠ`, `ত/থ`) and sibilants (`শ/স/ষ`) avoid aliasing artifacts.
pub struct WindowedSincResampler {
    channels: usize,
    src_rate: u32,
    step: f64,
    cutoff: f64,
    half_taps: usize,
    channel_rem: Vec<f32>,
    history: Vec<f32>,
    out_index: u64,
    drained_input: u64,
}

impl WindowedSincResampler {
    pub fn new(channels: usize, src_rate: u32) -> Self {
        let step = if src_rate == 0 {
            1.0
        } else {
            src_rate as f64 / TARGET_SAMPLE_RATE as f64
        };
        // Normalized cutoff (cycles per input sample): 0.44 * dst_nyquist preserves up to ~7.04 kHz
        // while leaving transition headroom below the 8 kHz Nyquist ceiling at 16 kHz output.
        let cutoff = if src_rate == 0 {
            0.44
        } else {
            0.44 * (TARGET_SAMPLE_RATE as f64 / src_rate as f64).min(1.0)
        };
        let half_taps = (8.0 * step.max(1.0)).ceil().clamp(12.0, 64.0) as usize;
        Self {
            channels,
            src_rate,
            step,
            cutoff,
            half_taps,
            channel_rem: Vec::new(),
            history: Vec::new(),
            out_index: 0,
            drained_input: 0,
        }
    }

    pub fn channels(&self) -> usize {
        self.channels
    }

    pub fn src_rate(&self) -> u32 {
        self.src_rate
    }

    #[inline]
    fn current_pos(&self) -> f64 {
        (self.out_index as f64 * self.step) - (self.drained_input as f64)
    }

    fn append_interleaved_as_mono(&mut self, interleaved: &[f32]) {
        if interleaved.is_empty() || self.channels == 0 {
            return;
        }
        let ch = self.channels;
        if ch == 1 {
            self.history.extend_from_slice(interleaved);
            return;
        }
        if self.channel_rem.is_empty() {
            let frames = interleaved.len() / ch;
            self.history.reserve(frames);
            for frame in interleaved.chunks_exact(ch) {
                let sum: f32 = frame.iter().copied().sum();
                self.history.push(sum / ch as f32);
            }
            let rem = interleaved.len() % ch;
            if rem > 0 {
                self.channel_rem
                    .extend_from_slice(&interleaved[interleaved.len() - rem..]);
            }
        } else {
            self.channel_rem.extend_from_slice(interleaved);
            let combined = std::mem::take(&mut self.channel_rem);
            let frames = combined.len() / ch;
            self.history.reserve(frames);
            for frame in combined.chunks_exact(ch) {
                let sum: f32 = frame.iter().copied().sum();
                self.history.push(sum / ch as f32);
            }
            let rem = combined.len() % ch;
            if rem > 0 {
                self.channel_rem
                    .extend_from_slice(&combined[combined.len() - rem..]);
            }
        }
    }

    fn eval_sample(&self, pos: f64) -> f32 {
        let center = pos.floor() as isize;
        let r = self.half_taps as isize;
        let r_f64 = self.half_taps as f64;
        let two_fc = 2.0 * self.cutoff;
        let pi = std::f64::consts::PI;

        let mut acc = 0.0_f64;
        let mut weight_sum = 0.0_f64;
        let hist_len = self.history.len() as isize;

        for k in (center - r)..=(center + r) {
            let t = pos - k as f64;
            if t.abs() >= r_f64 {
                continue;
            }
            let sinc = {
                let x = two_fc * t;
                if x.abs() < 1e-12 {
                    1.0
                } else {
                    let px = pi * x;
                    px.sin() / px
                }
            };
            let window = 0.5 * (1.0 + (pi * t / r_f64).cos());
            let w = sinc * window;
            let sample = if k >= 0 && k < hist_len {
                self.history[k as usize] as f64
            } else {
                0.0
            };
            acc += sample * w;
            weight_sum += w;
        }

        if weight_sum.abs() > 1e-12 {
            (acc / weight_sum) as f32
        } else {
            0.0
        }
    }

    /// Push a chunk of interleaved samples and emit all anti-aliased 16 kHz mono samples
    /// whose full sinc window is available.
    pub fn process(&mut self, interleaved: &[f32]) -> Vec<f32> {
        if interleaved.is_empty() || self.channels == 0 || self.src_rate == 0 {
            return Vec::new();
        }
        self.append_interleaved_as_mono(interleaved);

        if self.src_rate == TARGET_SAMPLE_RATE {
            self.out_index = 0;
            self.drained_input = 0;
            return std::mem::take(&mut self.history);
        }

        let r = self.half_taps;
        let est = ((self.history.len() as f64) / self.step).ceil() as usize + 1;
        let mut out = Vec::with_capacity(est);

        loop {
            let pos = self.current_pos();
            if pos >= 0.0 && (pos.floor() as usize) + r < self.history.len() {
                out.push(self.eval_sample(pos));
                self.out_index += 1;
            } else {
                break;
            }
        }

        let next_floor = self.current_pos().floor().max(0.0) as usize;
        let keep_from = next_floor.saturating_sub(r).min(self.history.len());
        if keep_from > 0 {
            self.history.drain(0..keep_from);
            self.drained_input += keep_from as u64;
        }
        out
    }

    /// Flush remaining tail samples at end-of-stream and reset internal buffers.
    pub fn flush(&mut self) -> Vec<f32> {
        if self.channels == 0 || self.src_rate == 0 || self.history.is_empty() {
            self.history.clear();
            self.channel_rem.clear();
            self.out_index = 0;
            self.drained_input = 0;
            return Vec::new();
        }
        if self.src_rate == TARGET_SAMPLE_RATE {
            self.out_index = 0;
            self.drained_input = 0;
            self.channel_rem.clear();
            return std::mem::take(&mut self.history);
        }

        let limit = self.history.len() as f64 - 1e-9;
        let mut out = Vec::new();
        loop {
            let pos = self.current_pos();
            if pos < limit {
                out.push(self.eval_sample(pos));
                self.out_index += 1;
            } else {
                break;
            }
        }
        self.history.clear();
        self.channel_rem.clear();
        self.out_index = 0;
        self.drained_input = 0;
        out
    }
}

/// Downmix interleaved multi-channel PCM to mono and resample to 16 kHz with a
/// low-pass Hann-windowed sinc anti-aliasing filter.
pub fn downmix_and_resample_16k(interleaved: &[f32], channels: usize, src_rate: u32) -> Vec<f32> {
    if interleaved.is_empty() || channels == 0 || src_rate == 0 {
        return Vec::new();
    }
    let mut resampler = WindowedSincResampler::new(channels, src_rate);
    let mut out = resampler.process(interleaved);
    out.extend(resampler.flush());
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

/// Pure-Rust adaptive Voice Activity Detector using frame RMS, zero-crossing rate,
/// noise-floor EMA tracking, and hangover frames.
#[derive(Debug, Clone)]
pub struct AdaptiveVad {
    frame_samples: usize,
    noise_floor: f32,
    min_speech_rms: f32,
    hangover_frames: usize,
    hangover_remaining: usize,
}

impl Default for AdaptiveVad {
    fn default() -> Self {
        Self::new()
    }
}

impl AdaptiveVad {
    pub fn new() -> Self {
        Self::with_sample_rate(TARGET_SAMPLE_RATE)
    }

    pub fn with_sample_rate(sample_rate: u32) -> Self {
        let sr = sample_rate.max(8_000) as usize;
        Self {
            frame_samples: (sr * 20) / 1000, // 20 ms
            noise_floor: 0.002,
            min_speech_rms: 0.0040,
            hangover_frames: 12, // 240 ms tail to preserve trailing aspirates & word pauses
            hangover_remaining: 0,
        }
    }

    pub fn frame_samples(&self) -> usize {
        self.frame_samples
    }

    pub fn noise_floor(&self) -> f32 {
        self.noise_floor
    }

    pub fn reset(&mut self) {
        self.noise_floor = 0.002;
        self.hangover_remaining = 0;
    }

    pub fn seed_noise_floor(&mut self, floor: f32) {
        self.noise_floor = floor.clamp(0.0004, 0.03);
    }

    fn frame_features(frame: &[f32]) -> (f32, f32) {
        if frame.is_empty() {
            return (0.0, 0.0);
        }
        let rms = (frame.iter().map(|s| s * s).sum::<f32>() / frame.len() as f32).sqrt();
        if frame.len() < 2 {
            return (rms, 0.0);
        }
        let mut crossings = 0usize;
        for w in frame.windows(2) {
            if (w[0] >= 0.0) != (w[1] >= 0.0) {
                crossings += 1;
            }
        }
        let zcr = crossings as f32 / (frame.len() - 1) as f32;
        (rms, zcr)
    }

    /// Classify one frame and update internal noise-floor EMA & hangover state.
    pub fn is_speech_frame(&mut self, frame: &[f32]) -> bool {
        let (is_active, _raw) = self.classify_frame(frame);
        is_active
    }

    /// Returns `(is_active_including_hangover, is_raw_voiced_trigger)`.
    fn classify_frame(&mut self, frame: &[f32]) -> (bool, bool) {
        let (rms, zcr) = Self::frame_features(frame);

        let energy_thresh = (self.noise_floor * 2.8).max(self.min_speech_rms);
        let fricative_thresh = (self.noise_floor * 1.9).max(0.0028);

        let raw_speech = if zcr > 0.72 {
            // Very high-ZCR electrical hiss needs noticeably stronger energy to trigger.
            rms >= energy_thresh * 1.4
        } else if rms >= energy_thresh {
            true
        } else {
            // Preserve unvoiced Bengali sibilants/aspirates when energy lifts above floor
            // inside or right after voiced speech.
            self.hangover_remaining > 0 && (0.15..=0.65).contains(&zcr) && rms >= fricative_thresh
        };

        if raw_speech {
            self.hangover_remaining = self.hangover_frames;
            // Very slow downward-only drift during speech so noise floor doesn't chase voice.
            if rms < self.noise_floor {
                self.noise_floor = (self.noise_floor * 0.90 + rms * 0.10).clamp(0.0004, 0.03);
            }
            (true, true)
        } else {
            // Update noise floor asymmetrically: faster down, gentle up.
            if rms < self.noise_floor {
                self.noise_floor = (self.noise_floor * 0.85 + rms * 0.15).clamp(0.0004, 0.03);
            } else {
                self.noise_floor = (self.noise_floor * 0.98 + rms * 0.02).clamp(0.0004, 0.03);
            }

            if self.hangover_remaining > 0 {
                self.hangover_remaining -= 1;
                (true, false)
            } else {
                (false, false)
            }
        }
    }

    /// Detect `[start, end)` sample indices covering active speech (including 160 ms padding).
    /// Returns `None` if no speech is detected.
    pub fn detect_speech_bounds(&mut self, samples_16k: &[f32]) -> Option<(usize, usize)> {
        if samples_16k.is_empty() {
            return None;
        }
        let frame_len = self.frame_samples.max(1);
        let pad = 2_560usize; // 160 ms safety margin at 16 kHz

        let mut rms_vals: Vec<f32> = Vec::new();
        let mut zcr_sum = 0.0_f32;
        let mut feat_count = 0usize;
        for chunk in samples_16k.chunks(frame_len) {
            if chunk.len() < frame_len / 5 && samples_16k.len() >= frame_len {
                continue;
            }
            let (rms, zcr) = Self::frame_features(chunk);
            rms_vals.push(rms);
            zcr_sum += zcr;
            feat_count += 1;
        }
        if rms_vals.is_empty() {
            return None;
        }
        rms_vals.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
        let p20 = rms_vals[rms_vals.len() / 5];
        let max_rms = *rms_vals.last().unwrap_or(&0.0);
        let mean_zcr = zcr_sum / feat_count.max(1) as f32;

        // Pure silence or sub-floor electrical noise.
        if max_rms < self.min_speech_rms {
            return None;
        }
        // Stationary broadband hiss has high ZCR and flat RMS envelope (no speech modulation).
        if feat_count >= 10 && mean_zcr >= 0.35 && (max_rms / p20.max(1e-6)) < 1.8 {
            return None;
        }

        // Seed noise floor conservatively so continuous all-speech clips aren't swallowed.
        let floor_cap = if mean_zcr >= 0.30 { 0.03 } else { 0.008 };
        self.hangover_remaining = 0;
        self.noise_floor = p20.clamp(0.0004, floor_cap);

        let initial_energy_thresh = (self.noise_floor * 2.8).max(self.min_speech_rms);
        let mut first_raw: Option<usize> = None;
        let mut last_active: Option<usize> = None;
        let mut raw_count = 0usize;
        let mut strong_frame_seen = false;

        for (idx, chunk) in samples_16k.chunks(frame_len).enumerate() {
            let (rms, _) = Self::frame_features(chunk);
            let (active, raw) = self.classify_frame(chunk);
            let start = idx * frame_len;
            let end = (start + chunk.len()).min(samples_16k.len());

            if raw {
                raw_count += 1;
                if rms >= initial_energy_thresh * 1.5 {
                    strong_frame_seen = true;
                }
                if first_raw.is_none() {
                    first_raw = Some(start);
                }
                last_active = Some(end);
            } else if active && first_raw.is_some() {
                last_active = Some(end);
            }
        }

        if raw_count == 0 || (raw_count < 2 && !strong_frame_seen) {
            return None;
        }

        match (first_raw, last_active) {
            (Some(s), Some(e)) if e > s => {
                let start = s.saturating_sub(pad);
                let end = (e + pad).min(samples_16k.len());
                Some((start, end))
            }
            _ => None,
        }
    }
}

/// Strip leading & trailing silence from 16 kHz audio using pure-Rust `AdaptiveVad`.
///
/// Returns an **empty `Vec`** when no speech frames are detected so downstream AGC never
/// amplifies dead silence or steady microphone hiss.
pub fn trim_silence_adaptive_16k(samples_16k: &[f32]) -> Vec<f32> {
    let mut vad = AdaptiveVad::new();
    match vad.detect_speech_bounds(samples_16k) {
        Some((start, end)) => samples_16k[start..end].to_vec(),
        None => Vec::new(),
    }
}

/// Strip leading & trailing silence from 16 kHz dictation audio safely via `AdaptiveVad`.
pub fn trim_silence_16k(samples_16k: &[f32]) -> Vec<f32> {
    trim_silence_adaptive_16k(samples_16k)
}

/// Normalize low-volume / whispered speech before ASR while skipping near-silent buffers
/// and capping gain to prevent background hiss amplification.
pub fn normalize_whisper_agc(samples: &[f32]) -> Vec<f32> {
    if samples.is_empty() {
        return Vec::new();
    }
    let rms = (samples.iter().map(|s| s * s).sum::<f32>() / samples.len() as f32).sqrt();
    if rms < 0.002 {
        return samples.to_vec();
    }
    let peak = samples.iter().fold(0.0_f32, |acc, &x| acc.max(x.abs()));
    if peak < 1e-4 {
        return samples.to_vec();
    }
    let target_peak = 0.75_f32;
    let gain = (target_peak / peak).clamp(1.0, 6.0);
    samples
        .iter()
        .map(|&s| (s * gain).clamp(-0.99, 0.99))
        .collect()
}

/// Estimate speech duration using `AdaptiveVad` frame classification.
pub fn estimate_speech_duration_secs(samples_16k: &[f32]) -> f64 {
    if samples_16k.is_empty() {
        return 0.0;
    }
    let mut vad = AdaptiveVad::new();
    if vad.detect_speech_bounds(samples_16k).is_none() {
        return 0.0;
    }
    // Re-scan using the seeded floor to count voiced frames without hangover inflation.
    let mut voiced_frames = 0usize;
    let frame_len = VAD_FRAME_SAMPLES;
    let energy_thresh = (vad.noise_floor() * 2.8).max(0.0040);
    for chunk in samples_16k.chunks(frame_len) {
        let rms = (chunk.iter().map(|s| s * s).sum::<f32>() / chunk.len() as f32).sqrt();
        if rms >= energy_thresh {
            voiced_frames += 1;
        }
    }
    voiced_frames as f64 * 0.020
}

/// Encode 16 kHz mono f32 audio into PCM16 WAV bytes (for Whisper API / storage / playback).
pub fn encode_wav_16k(samples_16k: &[f32]) -> Result<Vec<u8>> {
    let spec = hound::WavSpec {
        channels: 1,
        sample_rate: TARGET_SAMPLE_RATE,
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

/// Parse RIFF/WAVE bytes properly (skipping arbitrary metadata chunks like `LIST`/`JUNK`/`INFO`),
/// supporting PCM integer (8/16/24/32-bit), IEEE float (32/64-bit), and `WAVE_FORMAT_EXTENSIBLE`,
/// then downmixing and anti-alias resampling to 16 kHz mono `f32`.
pub fn decode_wav_16k_to_f32(wav_bytes: &[u8]) -> Result<Vec<f32>> {
    if wav_bytes.len() < 12 || &wav_bytes[0..4] != b"RIFF" || &wav_bytes[8..12] != b"WAVE" {
        return Err(LocalFlowError::Audio("Invalid RIFF/WAVE header".into()));
    }

    #[derive(Clone, Copy)]
    enum WavSampleKind {
        PcmInt,
        IeeeFloat,
    }

    let mut fmt: Option<(WavSampleKind, u16, u32, u16)> = None;
    let mut data_slice: Option<&[u8]> = None;

    let mut offset = 12usize;
    while offset + 8 <= wav_bytes.len() {
        let chunk_id = &wav_bytes[offset..offset + 4];
        let chunk_size = u32::from_le_bytes([
            wav_bytes[offset + 4],
            wav_bytes[offset + 5],
            wav_bytes[offset + 6],
            wav_bytes[offset + 7],
        ]) as usize;
        let payload_start = offset + 8;
        let payload_end = payload_start.saturating_add(chunk_size);
        if payload_end > wav_bytes.len() {
            // Allow truncated trailing data chunk only if we already parsed fmt, else fail clearly.
            if chunk_id == b"data" && payload_start < wav_bytes.len() {
                data_slice = Some(&wav_bytes[payload_start..]);
                break;
            }
            return Err(LocalFlowError::Audio(format!(
                "Truncated WAV chunk '{}'",
                String::from_utf8_lossy(chunk_id)
            )));
        }
        let payload = &wav_bytes[payload_start..payload_end];

        if chunk_id == b"fmt " {
            if payload.len() < 16 {
                return Err(LocalFlowError::Audio("Malformed WAV fmt chunk".into()));
            }
            let audio_format = u16::from_le_bytes([payload[0], payload[1]]);
            let channels = u16::from_le_bytes([payload[2], payload[3]]);
            let sample_rate = u32::from_le_bytes([payload[4], payload[5], payload[6], payload[7]]);
            let bits_per_sample = u16::from_le_bytes([payload[14], payload[15]]);

            let kind = match audio_format {
                1 => WavSampleKind::PcmInt,
                3 => WavSampleKind::IeeeFloat,
                0xFFFE if payload.len() >= 40 => {
                    let sub_format = u16::from_le_bytes([payload[24], payload[25]]);
                    match sub_format {
                        1 => WavSampleKind::PcmInt,
                        3 => WavSampleKind::IeeeFloat,
                        other => {
                            return Err(LocalFlowError::Audio(format!(
                                "Unsupported WAV extensible subformat: {other}"
                            )));
                        }
                    }
                }
                other => {
                    return Err(LocalFlowError::Audio(format!(
                        "Unsupported WAV audio format tag: {other}"
                    )));
                }
            };
            fmt = Some((kind, channels, sample_rate, bits_per_sample));
        } else if chunk_id == b"data" {
            data_slice = Some(payload);
        }

        // RIFF chunks are word-aligned (padded with 1 byte if chunk_size is odd).
        offset = payload_end + (chunk_size & 1);
    }

    let (kind, channels, sample_rate, bits_per_sample) =
        fmt.ok_or_else(|| LocalFlowError::Audio("WAV missing 'fmt ' chunk".into()))?;
    let data =
        data_slice.ok_or_else(|| LocalFlowError::Audio("WAV missing 'data' chunk".into()))?;

    if channels == 0 || sample_rate == 0 {
        return Err(LocalFlowError::Audio(
            "WAV has invalid zero channels or sample rate".into(),
        ));
    }

    let interleaved: Vec<f32> = match (kind, bits_per_sample) {
        (WavSampleKind::PcmInt, 8) => data.iter().map(|&b| (b as f32 - 128.0) / 128.0).collect(),
        (WavSampleKind::PcmInt, 16) => data
            .chunks_exact(2)
            .map(|c| i16::from_le_bytes([c[0], c[1]]) as f32 / 32768.0)
            .collect(),
        (WavSampleKind::PcmInt, 24) => data
            .chunks_exact(3)
            .map(|c| {
                let raw = ((c[2] as i8 as i32) << 16) | ((c[1] as i32) << 8) | (c[0] as i32);
                raw as f32 / 8_388_608.0
            })
            .collect(),
        (WavSampleKind::PcmInt, 32) => data
            .chunks_exact(4)
            .map(|c| i32::from_le_bytes([c[0], c[1], c[2], c[3]]) as f32 / 2_147_483_648.0)
            .collect(),
        (WavSampleKind::IeeeFloat, 32) => data
            .chunks_exact(4)
            .map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]]))
            .collect(),
        (WavSampleKind::IeeeFloat, 64) => data
            .chunks_exact(8)
            .map(|c| f64::from_le_bytes([c[0], c[1], c[2], c[3], c[4], c[5], c[6], c[7]]) as f32)
            .collect(),
        (_, bits) => {
            return Err(LocalFlowError::Audio(format!(
                "Unsupported WAV bit depth: {bits}-bit"
            )));
        }
    };

    Ok(downmix_and_resample_16k(
        &interleaved,
        channels as usize,
        sample_rate,
    ))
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

/// Play a clean-room chime asynchronously with explicit gain (`0.0..=2.0`).
pub fn play_chime_async_with_volume(kind: ChimeKind, volume: f32) {
    let clamped = volume.clamp(0.0, 2.0);
    if clamped <= 0.001 {
        return;
    }
    std::thread::spawn(move || {
        if let Ok(wav) = synthesize_chime_wav(kind) {
            if let Ok((_stream, handle)) = rodio::OutputStream::try_default() {
                if let Ok(sink) = rodio::Sink::try_new(&handle) {
                    if let Ok(src) = rodio::Decoder::new_wav(Cursor::new(wav)) {
                        sink.set_volume(clamped);
                        sink.append(src);
                        sink.sleep_until_end();
                    }
                }
            }
        }
    });
}

/// Play a clean-room chime asynchronously on a detached thread without blocking dictation.
pub fn play_chime_async(kind: ChimeKind) {
    play_chime_async_with_volume(kind, 1.0);
}

/// C1-continuous soft-knee limiter (linear below `0.75`, smooth `tanh` shoulder up to `0.99`).
#[inline]
pub fn soft_limit_sample(x: f32) -> f32 {
    const KNEE: f32 = 0.75;
    const CEILING: f32 = 0.99;
    const HEADROOM: f32 = CEILING - KNEE;
    let abs_x = x.abs();
    if abs_x <= KNEE {
        x
    } else {
        x.signum() * (KNEE + HEADROOM * ((abs_x - KNEE) / HEADROOM).tanh())
    }
}

/// Mix microphone and system loopback 16 kHz mono slices with continuous soft-knee limiting.
pub fn mix_mic_and_system(mic: &[f32], sys: &[f32]) -> Vec<f32> {
    if mic.is_empty() {
        return sys.iter().map(|&s| soft_limit_sample(s)).collect();
    }
    if sys.is_empty() {
        return mic.iter().map(|&m| soft_limit_sample(m)).collect();
    }
    let len = mic.len().max(sys.len());
    let mut out = Vec::with_capacity(len);
    for i in 0..len {
        let m = mic.get(i).copied().unwrap_or(0.0);
        let s = sys.get(i).copied().unwrap_or(0.0);
        out.push(soft_limit_sample(m + s));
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
                    if is_virtual_audio_device_name(&name) {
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

    let mut resampler = WindowedSincResampler::new(channels, src_rate);
    let mut push_f32 = move |f32_data: &[f32]| {
        let mono = resampler.process(f32_data);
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
        cpal::SampleFormat::I16 => {
            let mut scratch = Vec::<f32>::new();
            device.build_input_stream(
                &config,
                move |data: &[i16], _| {
                    scratch.clear();
                    scratch.extend(data.iter().map(|&s| s as f32 / i16::MAX as f32));
                    push_f32(&scratch);
                },
                err_fn,
                None,
            )
        }
        cpal::SampleFormat::U16 => {
            let mut scratch = Vec::<f32>::new();
            device.build_input_stream(
                &config,
                move |data: &[u16], _| {
                    scratch.clear();
                    scratch.extend(data.iter().map(|&s| (s as f32 / 32768.0) - 1.0));
                    push_f32(&scratch);
                },
                err_fn,
                None,
            )
        }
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

    fn sine_wave(freq_hz: f32, sample_rate: u32, samples: usize, amp: f32) -> Vec<f32> {
        (0..samples)
            .map(|i| {
                let t = i as f32 / sample_rate as f32;
                (2.0 * std::f32::consts::PI * freq_hz * t).sin() * amp
            })
            .collect()
    }

    fn rms(samples: &[f32]) -> f32 {
        if samples.is_empty() {
            return 0.0;
        }
        (samples.iter().map(|s| s * s).sum::<f32>() / samples.len() as f32).sqrt()
    }

    #[test]
    fn resamples_48k_stereo_to_16k_mono_and_encodes_wav() {
        let stereo_48k = vec![0.2_f32; 48_000 * 2]; // 1 sec stereo
        let mono_16k = downmix_and_resample_16k(&stereo_48k, 2, 48_000);
        assert_eq!(mono_16k.len(), 16_000);
        let wav = encode_wav_16k(&mono_16k).unwrap();
        assert!(wav.starts_with(b"RIFF"));
    }

    #[test]
    fn windowed_sinc_attenuates_high_frequency_aliasing_and_preserves_phase_across_chunks() {
        // 16 kHz tone at 48 kHz input would alias directly to DC / distortion without low-pass.
        let hi_tone = sine_wave(16_000.0, 48_000, 48_000, 0.8);
        let hi_out = downmix_and_resample_16k(&hi_tone, 1, 48_000);
        let hi_rms = rms(&hi_out[100..hi_out.len() - 100]);
        assert!(
            hi_rms < 0.02,
            "16 kHz ultrasonic tone should be strongly attenuated before 16 kHz decimation, got rms={hi_rms}"
        );

        // 2 kHz passband tone stays crisp and chunked streaming matches one-shot.
        let voice_tone = sine_wave(2_000.0, 44_100, 22_050, 0.6);
        let oneshot = downmix_and_resample_16k(&voice_tone, 1, 44_100);
        let pass_rms = rms(&oneshot[100..oneshot.len() - 100]);
        assert!(
            pass_rms > 0.35,
            "2 kHz voice tone should pass cleanly, got rms={pass_rms}"
        );

        let mut streaming = WindowedSincResampler::new(1, 44_100);
        let mut streamed = Vec::new();
        for chunk in voice_tone.chunks(317) {
            streamed.extend(streaming.process(chunk));
        }
        streamed.extend(streaming.flush());
        assert_eq!(streamed.len(), oneshot.len());
        let max_diff = streamed
            .iter()
            .zip(oneshot.iter())
            .map(|(a, b)| (a - b).abs())
            .fold(0.0_f32, f32::max);
        assert!(
            max_diff < 1e-5,
            "streaming resampler drifted from one-shot: max_diff={max_diff}"
        );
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
    fn mixes_mic_and_system_with_smooth_continuous_soft_limiter() {
        let mic = vec![0.6_f32; 8];
        let sys = vec![0.6_f32; 4];
        let mixed = mix_mic_and_system(&mic, &sys);
        assert_eq!(mixed.len(), 8);
        assert!(mixed[0] < 0.99 && mixed[0] > 0.7);
        assert!((mixed[6] - 0.6).abs() < 1e-5);

        // Verify C1 continuity right across the 0.75 knee (no step discontinuity).
        let below = soft_limit_sample(0.7499);
        let at = soft_limit_sample(0.75);
        let above = soft_limit_sample(0.7501);
        assert!((at - below).abs() < 2e-4);
        assert!((above - at).abs() < 2e-4);
        assert!(soft_limit_sample(5.0) < 0.991 && soft_limit_sample(5.0) > 0.989);
        assert!(soft_limit_sample(-5.0) > -0.991 && soft_limit_sample(-5.0) < -0.989);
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
    fn adaptive_vad_returns_empty_on_silence_and_prevents_agc_hiss() {
        // Pure zero silence (both short <= 1s and long 3s).
        assert!(trim_silence_adaptive_16k(&vec![0.0_f32; 16_000]).is_empty());
        assert!(trim_silence_16k(&vec![0.0_f32; 48_000]).is_empty());

        // Low-level mic floor hiss (< 0.002 RMS).
        let mut lcg: u32 = 0x1234_5678;
        let hiss: Vec<f32> = (0..48_000)
            .map(|_| {
                lcg = lcg.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                (((lcg >> 16) as f32 / 32768.0) - 1.0) * 0.002
            })
            .collect();
        let trimmed_hiss = trim_silence_adaptive_16k(&hiss);
        assert!(
            trimmed_hiss.is_empty(),
            "steady hiss should yield empty Vec"
        );

        // Louder flat broadband hiss (RMS ~0.006, high ZCR, no envelope modulation).
        let loud_hiss: Vec<f32> = (0..48_000)
            .map(|_| {
                lcg = lcg.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                (((lcg >> 16) as f32 / 32768.0) - 1.0) * 0.010
            })
            .collect();
        assert!(
            trim_silence_adaptive_16k(&loud_hiss).is_empty(),
            "flat broadband noise should yield empty Vec"
        );

        // AGC skips near-silent buffers and caps gain at 6.0x.
        let tiny_noise = vec![0.0005_f32; 1_600];
        assert_eq!(normalize_whisper_agc(&tiny_noise), tiny_noise);

        let quiet_speech = vec![0.01_f32; 1_600];
        let boosted = normalize_whisper_agc(&quiet_speech);
        assert!(
            (boosted[0] - 0.06).abs() < 1e-4,
            "AGC must cap gain at 6x (got {})",
            boosted[0]
        );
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
        clip.extend(sine_wave(300.0, 16_000, 8_000, 0.08)); // 0.5s speech
        clip.extend(vec![0.0_f32; 16_000]); // 1s trailing silence
        let trimmed = trim_silence_16k(&clip);
        assert!(trimmed.len() < 20_000, "trimmed len={}", trimmed.len());
        assert!(trimmed.len() >= 8_000, "trimmed len={}", trimmed.len());
    }

    #[test]
    fn detects_virtual_devices_and_resolves_priority() {
        assert!(is_virtual_audio_device_name("Stereo Mix (Realtek Audio)"));
        assert!(is_virtual_audio_device_name(
            "CABLE Output (VB-Audio Virtual Cable)"
        ));
        assert!(is_virtual_audio_device_name("Krisp Microphone"));
        assert!(is_virtual_audio_device_name("BlackHole 2ch"));
        assert!(is_virtual_audio_device_name("Built-in Audio.monitor"));
        assert!(is_virtual_audio_device_name("What U Hear"));
        assert!(!is_virtual_audio_device_name("Blue Yeti USB Microphone"));

        let devices = vec![
            AudioInputDevice {
                id: "default".into(),
                name: "Auto-detect (VB-Cable Output)".into(),
                is_default: true,
                is_virtual: true,
            },
            AudioInputDevice {
                id: "cable".into(),
                name: "VB-Cable Output".into(),
                is_default: false,
                is_virtual: true,
            },
            AudioInputDevice {
                id: "yeti".into(),
                name: "Blue Yeti".into(),
                is_default: false,
                is_virtual: false,
            },
        ];

        // Virtual preferred mic skipped when include_virtual == false -> picks physical mic.
        assert_eq!(
            resolve_preferred_device(&devices, &["cable".into(), "missing".into()], false)
                .as_deref(),
            Some("yeti")
        );
        // Virtual preferred mic honored when include_virtual == true.
        assert_eq!(
            resolve_preferred_device(&devices, &["cable".into()], true).as_deref(),
            Some("cable")
        );
    }

    #[test]
    fn silent_mic_detector_and_manual_session_guards_work() {
        let session = RecordingSession::new_manual_buffer();
        session.push_mono_16k(&vec![0.0002_f32; 16_000]); // 1.0 s < 1.5 s
        assert!(!session.is_mic_silent());
        session.push_mono_16k(&vec![0.0002_f32; 16_000]); // 2.0 s total
        assert!(session.is_mic_silent());

        // Real speech clears silent-mic warning.
        let speech_session = RecordingSession::new_manual_buffer();
        speech_session.push_mono_16k(&vec![0.0_f32; 24_000]);
        speech_session.push_mono_16k(&sine_wave(440.0, 16_000, 3_200, 0.05));
        assert!(!speech_session.is_mic_silent());

        // stop_flag prevents late pushes from appending after stop.
        speech_session.stop_flag.store(true, Ordering::Release);
        let len_before = speech_session.snapshot_samples().len();
        speech_session.push_mono_16k(&vec![0.5_f32; 500]);
        assert_eq!(speech_session.snapshot_samples().len(), len_before);
    }

    #[test]
    fn decode_wav_16k_parses_metadata_chunks_and_formats() {
        // Build a 32-bit float stereo 48 kHz WAV with a JUNK metadata chunk BEFORE `data`.
        let mut wav = Vec::new();
        wav.extend_from_slice(b"RIFF");
        wav.extend_from_slice(&0u32.to_le_bytes()); // placeholder size
        wav.extend_from_slice(b"WAVE");

        // `JUNK` chunk (odd length = 5 to verify word-alignment padding!).
        wav.extend_from_slice(b"JUNK");
        wav.extend_from_slice(&5u32.to_le_bytes());
        wav.extend_from_slice(b"hello");
        wav.push(0); // pad byte

        // `fmt ` chunk (IEEE float, 2ch, 48kHz, 32-bit).
        wav.extend_from_slice(b"fmt ");
        wav.extend_from_slice(&16u32.to_le_bytes());
        wav.extend_from_slice(&3u16.to_le_bytes()); // IEEE float
        wav.extend_from_slice(&2u16.to_le_bytes()); // stereo
        wav.extend_from_slice(&48_000u32.to_le_bytes());
        wav.extend_from_slice(&(48_000u32 * 8).to_le_bytes()); // byte rate
        wav.extend_from_slice(&8u16.to_le_bytes()); // block align
        wav.extend_from_slice(&32u16.to_le_bytes()); // bits per sample

        // `data` chunk: 480 stereo frames (10 ms) of 0.25.
        let payload_len = 480 * 2 * 4;
        wav.extend_from_slice(b"data");
        wav.extend_from_slice(&(payload_len as u32).to_le_bytes());
        for _ in 0..(480 * 2) {
            wav.extend_from_slice(&0.25_f32.to_le_bytes());
        }
        let riff_size = (wav.len() - 8) as u32;
        wav[4..8].copy_from_slice(&riff_size.to_le_bytes());

        let decoded = decode_wav_16k_to_f32(&wav).unwrap();
        assert_eq!(decoded.len(), 160); // 480 / 3
        let mid_avg = decoded[60..100].iter().sum::<f32>() / 40.0;
        assert!((mid_avg - 0.25).abs() < 0.01, "mid_avg={mid_avg}");

        // Also round-trip PCM16 output from encode_wav_16k.
        let tone = sine_wave(500.0, 16_000, 1_600, 0.4);
        let pcm16_wav = encode_wav_16k(&tone).unwrap();
        let rt = decode_wav_16k_to_f32(&pcm16_wav).unwrap();
        assert_eq!(rt.len(), tone.len());
        assert!((rt[10] - tone[10]).abs() < 1e-3);

        // Corrupt bytes fail explicitly.
        assert!(decode_wav_16k_to_f32(b"not a wav").is_err());
    }

    #[test]
    fn incremental_pause_chunk_reader_preserves_zero_drop_boundaries() {
        let session = RecordingSession::new_manual_buffer();
        let speech = sine_wave(320.0, 16_000, 16_000, 0.25);
        let pause = vec![0.0005_f32; 11_200]; // 700 ms silence tail
        session.push_mono_16k(&speech);
        session.push_mono_16k(&pause);

        let (len, tail_rms) = session.tail_rms(10_400).unwrap(); // 650 ms tail
        assert_eq!(len, 27_200);
        assert!(
            tail_rms < 0.002,
            "expected quiet pause tail, got {tail_rms}"
        );

        let chunk1 = session.read_samples_range(0, len);
        assert_eq!(chunk1.len(), 27_200);
        assert!((chunk1[100] - speech[100]).abs() < 1e-6);

        let tail = sine_wave(440.0, 16_000, 8_000, 0.3);
        session.push_mono_16k(&tail);
        let all = session.stop_and_take_samples();
        assert_eq!(all.len(), 35_200);
        assert_eq!(&all[len..], tail.as_slice());
    }
}
