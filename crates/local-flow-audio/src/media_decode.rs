use local_flow_core::{LocalFlowError, Result};
use std::fs::File;
use std::io::Read;
use std::path::Path;
#[cfg(not(target_os = "android"))]
use std::path::PathBuf;
use symphonia::core::audio::{SampleBuffer, SignalSpec};
use symphonia::core::codecs::{DecoderOptions, CODEC_TYPE_NULL};
use symphonia::core::errors::Error as SymphoniaError;
use symphonia::core::formats::FormatOptions;
use symphonia::core::io::MediaSourceStream;
use symphonia::core::meta::MetadataOptions;
use symphonia::core::probe::Hint;

use crate::WindowedSincResampler;

/// Bounded safety cap for streamed ffmpeg PCM decoding (~2 hours at 16 kHz mono f32 ≈ 460 MB).
#[cfg(not(target_os = "android"))]
const MAX_FFMPEG_PCM_SAMPLES: usize = 16_000 * 60 * 60 * 2;
#[cfg(not(target_os = "android"))]
const MAX_FFMPEG_STDERR_BYTES: usize = 64 * 1024;
const MAX_CONSECUTIVE_DECODE_ERRORS: usize = 25;

/// Decoded audio track ready for Whisper ASR (`16 kHz` mono `f32` PCM + duration).
#[derive(Debug, Clone)]
pub struct DecodedMediaAudio {
    pub samples_16k: Vec<f32>,
    pub duration_secs: f64,
    pub backend: String,
}

/// Extract and resample the primary audio track from any video or audio file into 16 kHz mono PCM.
///
/// Uses pure-Rust `symphonia` first (`.mp4`, `.m4a`, `.mp3`, `.wav`, `.ogg`, `.flac`, `.aac`),
/// then falls back on desktop to `ffmpeg` if available for containers such as `.mkv` or `.webm` Opus.
pub fn decode_media_to_mono_16k(path: &Path) -> Result<DecodedMediaAudio> {
    if !path.exists() {
        return Err(LocalFlowError::Audio(format!(
            "Media file not found: {}",
            path.display()
        )));
    }

    let mut symphonia_err: Option<LocalFlowError> = None;
    match decode_with_symphonia(path) {
        Ok(samples) if !samples.is_empty() => {
            let duration_secs = samples.len() as f64 / 16_000.0;
            return Ok(DecodedMediaAudio {
                samples_16k: samples,
                duration_secs,
                backend: "symphonia-rust".to_string(),
            });
        }
        Ok(_) => {
            tracing::warn!(
                "symphonia decoded 0 samples for {}, trying ffmpeg fallback",
                path.display()
            );
        }
        Err(e) => {
            tracing::warn!(
                "symphonia failed for {}: {e}; trying ffmpeg fallback",
                path.display()
            );
            symphonia_err = Some(e);
        }
    }

    #[cfg(not(target_os = "android"))]
    {
        match decode_with_ffmpeg(path) {
            Ok(samples) if !samples.is_empty() => {
                let duration_secs = samples.len() as f64 / 16_000.0;
                return Ok(DecodedMediaAudio {
                    samples_16k: samples,
                    duration_secs,
                    backend: "ffmpeg".to_string(),
                });
            }
            Ok(_) => {}
            Err(e) => {
                tracing::warn!("ffmpeg fallback failed for {}: {e}", path.display());
                if symphonia_err.is_none() {
                    return Err(e);
                }
            }
        }
    }

    if let Some(err) = symphonia_err {
        return Err(err);
    }

    Err(LocalFlowError::Audio(format!(
        "Could not extract an audio track from '{}'. Supported natively: MP4, M4A, MP3, WAV, OGG, FLAC (or MKV/WebM with ffmpeg installed).",
        path.file_name().and_then(|s| s.to_str()).unwrap_or("media")
    )))
}

/// Decode raw uploaded media bytes (e.g., from WebView `<input type=\"file\">`) to 16 kHz mono PCM.
pub fn decode_media_bytes_to_mono_16k(file_name: &str, bytes: &[u8]) -> Result<DecodedMediaAudio> {
    if bytes.is_empty() {
        return Err(LocalFlowError::Audio("Uploaded media file is empty".into()));
    }
    let ext = Path::new(file_name)
        .extension()
        .and_then(|e| e.to_str())
        .filter(|e| !e.is_empty() && e.chars().all(|c| c.is_ascii_alphanumeric()))
        .unwrap_or("bin");
    let tmp_path =
        std::env::temp_dir().join(format!("local_flow_media_{}.{}", uuid::Uuid::new_v4(), ext));
    std::fs::write(&tmp_path, bytes).map_err(|e| LocalFlowError::Audio(e.to_string()))?;
    let res = decode_media_to_mono_16k(&tmp_path);
    let _ = std::fs::remove_file(&tmp_path);
    res
}

fn decode_with_symphonia(path: &Path) -> Result<Vec<f32>> {
    let file = File::open(path).map_err(|e| LocalFlowError::Audio(e.to_string()))?;
    let mss = MediaSourceStream::new(Box::new(file), Default::default());

    let mut hint = Hint::new();
    if let Some(ext) = path.extension().and_then(|s| s.to_str()) {
        hint.with_extension(ext);
    }

    let probed = symphonia::default::get_probe()
        .format(
            &hint,
            mss,
            &FormatOptions::default(),
            &MetadataOptions::default(),
        )
        .map_err(|e| LocalFlowError::Audio(format!("Unsupported container: {e}")))?;

    let mut format = probed.format;
    let track = format
        .tracks()
        .iter()
        .find(|t| t.codec_params.codec != CODEC_TYPE_NULL && t.codec_params.channels.is_some())
        .or_else(|| {
            format.tracks().iter().find(|t| {
                t.codec_params.codec != CODEC_TYPE_NULL && t.codec_params.sample_rate.is_some()
            })
        })
        .ok_or_else(|| LocalFlowError::Audio("No supported audio track found in media".into()))?;

    let track_id = track.id;
    let fallback_sr = track.codec_params.sample_rate.unwrap_or(44_100);
    let mut decoder = symphonia::default::get_codecs()
        .make(&track.codec_params, &DecoderOptions::default())
        .map_err(|e| LocalFlowError::Audio(format!("Unsupported audio codec: {e}")))?;

    let mut out_16k = Vec::new();
    let mut sample_buf: Option<(u64, SignalSpec, SampleBuffer<f32>)> = None;
    let mut resampler: Option<WindowedSincResampler> = None;
    let mut consecutive_decode_errors = 0usize;

    loop {
        let packet = match format.next_packet() {
            Ok(p) => p,
            Err(SymphoniaError::IoError(err))
                if err.kind() == std::io::ErrorKind::UnexpectedEof =>
            {
                break;
            }
            Err(SymphoniaError::ResetRequired) => {
                decoder.reset();
                continue;
            }
            Err(e) => {
                return Err(LocalFlowError::Audio(format!("Packet read error: {e}")));
            }
        };

        if packet.track_id() != track_id {
            continue;
        }

        match decoder.decode(&packet) {
            Ok(decoded) => {
                consecutive_decode_errors = 0;
                let spec = *decoded.spec();
                let ch = spec.channels.count().max(1);
                let sr = if spec.rate > 0 {
                    spec.rate
                } else {
                    fallback_sr
                };
                let needed_frames = decoded.capacity() as u64;
                let needs_realloc = match sample_buf.as_ref() {
                    Some((cap, prev_spec, _)) => *cap < needed_frames || *prev_spec != spec,
                    None => true,
                };
                if needs_realloc {
                    sample_buf = Some((
                        needed_frames,
                        spec,
                        SampleBuffer::<f32>::new(needed_frames, spec),
                    ));
                }
                let (_, _, buf) = sample_buf.as_mut().expect("sample_buf initialized");
                buf.copy_interleaved_ref(decoded);

                let needs_new_resampler = match resampler.as_ref() {
                    Some(r) => r.channels() != ch || r.src_rate() != sr,
                    None => true,
                };
                if needs_new_resampler {
                    if let Some(prev) = resampler.as_mut() {
                        out_16k.extend(prev.flush());
                    }
                    resampler = Some(WindowedSincResampler::new(ch, sr));
                }
                let r = resampler.as_mut().expect("resampler initialized");
                let resampled = r.process(buf.samples());
                out_16k.extend_from_slice(&resampled);
            }
            Err(SymphoniaError::DecodeError(msg)) => {
                consecutive_decode_errors += 1;
                tracing::warn!(
                    "symphonia decode error ({consecutive_decode_errors}/{MAX_CONSECUTIVE_DECODE_ERRORS}): {msg}"
                );
                if consecutive_decode_errors >= MAX_CONSECUTIVE_DECODE_ERRORS {
                    return Err(LocalFlowError::Audio(format!(
                        "Aborting decode after {consecutive_decode_errors} consecutive corrupt packets: {msg}"
                    )));
                }
                continue;
            }
            Err(SymphoniaError::IoError(err))
                if err.kind() == std::io::ErrorKind::UnexpectedEof =>
            {
                break;
            }
            Err(e) => {
                return Err(LocalFlowError::Audio(format!("Decode error: {e}")));
            }
        }
    }

    if let Some(mut r) = resampler {
        out_16k.extend(r.flush());
    }

    Ok(out_16k)
}

#[cfg(not(target_os = "android"))]
fn find_ffmpeg_binary() -> Option<PathBuf> {
    if let Ok(status) = std::process::Command::new("ffmpeg")
        .arg("-version")
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
    {
        if status.success() {
            return Some(PathBuf::from("ffmpeg"));
        }
    }

    #[cfg(target_os = "windows")]
    {
        if let Ok(local_app) = std::env::var("LOCALAPPDATA") {
            let winget_pkgs = PathBuf::from(local_app)
                .join("Microsoft")
                .join("WinGet")
                .join("Packages");
            if let Ok(entries) = std::fs::read_dir(winget_pkgs) {
                for entry in entries.flatten() {
                    let name = entry.file_name().to_string_lossy().to_lowercase();
                    if name.contains("ffmpeg") {
                        if let Ok(sub) = std::fs::read_dir(entry.path()) {
                            for s in sub.flatten() {
                                let bin = s.path().join("bin").join("ffmpeg.exe");
                                if bin.exists() {
                                    return Some(bin);
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    None
}

#[cfg(not(target_os = "android"))]
fn decode_with_ffmpeg(path: &Path) -> Result<Vec<f32>> {
    use std::process::Stdio;

    let bin = find_ffmpeg_binary()
        .ok_or_else(|| LocalFlowError::Audio("ffmpeg binary not available".into()))?;
    let mut cmd = std::process::Command::new(bin);
    cmd.args(["-v", "error", "-i"])
        .arg(path)
        .args(["-vn", "-ac", "1", "-ar", "16000", "-f", "f32le", "pipe:1"])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000); // CREATE_NO_WINDOW
    }

    let mut child = cmd
        .spawn()
        .map_err(|e| LocalFlowError::Audio(e.to_string()))?;

    let stderr_pipe = child.stderr.take();
    let stderr_thread = std::thread::spawn(move || {
        let mut captured = Vec::new();
        if let Some(err) = stderr_pipe {
            let _ = err
                .take(MAX_FFMPEG_STDERR_BYTES as u64)
                .read_to_end(&mut captured);
        }
        String::from_utf8_lossy(&captured).trim().to_string()
    });

    let mut stdout = child
        .stdout
        .take()
        .ok_or_else(|| LocalFlowError::Audio("Failed to capture ffmpeg stdout pipe".into()))?;

    let mut samples = Vec::new();
    let mut buf = [0u8; 64 * 1024];
    let mut carry = Vec::<u8>::with_capacity(4);

    loop {
        let n = stdout
            .read(&mut buf)
            .map_err(|e| LocalFlowError::Audio(format!("ffmpeg read error: {e}")))?;
        if n == 0 {
            break;
        }

        let mut offset = 0usize;
        if !carry.is_empty() {
            while carry.len() < 4 && offset < n {
                carry.push(buf[offset]);
                offset += 1;
            }
            if carry.len() == 4 {
                if samples.len() >= MAX_FFMPEG_PCM_SAMPLES {
                    let _ = child.kill();
                    let _ = child.wait();
                    let _ = stderr_thread.join();
                    return Err(LocalFlowError::Audio(
                        "Media audio exceeds maximum supported length (2 hours)".into(),
                    ));
                }
                samples.push(f32::from_le_bytes([carry[0], carry[1], carry[2], carry[3]]));
                carry.clear();
            }
        }

        let slice = &buf[offset..n];
        let full_samples = slice.len() / 4;
        if samples.len().saturating_add(full_samples) > MAX_FFMPEG_PCM_SAMPLES {
            let _ = child.kill();
            let _ = child.wait();
            let _ = stderr_thread.join();
            return Err(LocalFlowError::Audio(
                "Media audio exceeds maximum supported length (2 hours)".into(),
            ));
        }

        for chunk in slice.chunks_exact(4) {
            samples.push(f32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]));
        }
        let rem = slice.len() % 4;
        if rem > 0 {
            carry.extend_from_slice(&slice[slice.len() - rem..]);
        }
    }

    let status = child
        .wait()
        .map_err(|e| LocalFlowError::Audio(e.to_string()))?;
    let stderr_msg = stderr_thread.join().unwrap_or_default();

    if !status.success() {
        return Err(LocalFlowError::Audio(format!(
            "ffmpeg failed: {stderr_msg}"
        )));
    }

    Ok(samples)
}
