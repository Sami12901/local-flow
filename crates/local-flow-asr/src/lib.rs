use local_flow_audio::{encode_wav_16k, normalize_whisper_agc, trim_silence_adaptive_16k};
use local_flow_core::{AsrProviderConfig, LocalFlowError, ModelCatalogEntry, ModelKind, Result};
use reqwest::multipart::{Form, Part};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::io::{BufReader, Read};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, LazyLock};
use std::time::Duration;
use tokio::io::AsyncWriteExt;

/// Conservative token budget for Whisper's initial prompt (~224-token hard limit in decoder).
pub const MAX_PROMPT_TOKEN_BUDGET: usize = 180;
/// Timeout applied to BYOK cloud ASR HTTP requests.
const BYOK_HTTP_TIMEOUT: Duration = Duration::from_secs(45);
/// Long-audio chunk window & overlap for seamless word-boundary decoding.
const LONG_AUDIO_CHUNK_SECS: usize = 25;
const LONG_AUDIO_OVERLAP_SECS: usize = 2;

static ASR_HTTP_CLIENT: LazyLock<reqwest::Client> = LazyLock::new(|| {
    reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(15))
        .timeout(BYOK_HTTP_TIMEOUT)
        .user_agent(concat!(
            "LocalFlow/",
            env!("CARGO_PKG_VERSION"),
            " (+https://github.com/Sami12901/local-flow)"
        ))
        .build()
        .unwrap_or_else(|_| reqwest::Client::new())
});

/// Decoding quality/speed profile for local Whisper inference.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DecodingProfile {
    Fast,
    #[default]
    Balanced,
    AccurateBangla,
}

impl DecodingProfile {
    pub fn from_str_lossy(value: &str) -> Self {
        match value.trim().to_ascii_lowercase().replace('-', "_").as_str() {
            "fast" | "speed" | "greedy" => Self::Fast,
            "accurate_bangla" | "accuratebangla" | "accurate" | "bangla" | "bn" => {
                Self::AccurateBangla
            }
            _ => Self::Balanced,
        }
    }
}

/// Optional per-call transcription tuning passed to `*_with_options` entry points.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct TranscribeOptions {
    pub profile: DecodingProfile,
    pub enable_vad_server: bool,
}

impl Default for TranscribeOptions {
    fn default() -> Self {
        Self {
            profile: DecodingProfile::Balanced,
            enable_vad_server: true,
        }
    }
}

#[derive(Debug, Clone, Copy)]
struct DecodeParams {
    beam_size: u8,
    best_of: u8,
    temperature: &'static str,
    temperature_inc: Option<&'static str>,
    no_speech_thold: Option<&'static str>,
    entropy_thold: Option<&'static str>,
    logprob_thold: Option<&'static str>,
}

fn resolve_decode_params(
    profile: DecodingProfile,
    _model_id: &str,
    _normalized_langs: &[String],
) -> (DecodingProfile, DecodeParams) {
    // Keep Balanced fast single-pass greedy (`beam_size = 1`) with fallback thresholds so real-time
    // dictation feels snappy on laptops (3-5x faster than beam=5). `AccurateBangla` stays explicitly
    // selectable in Settings for noisy/maximum-precision Bengali recordings.
    let params = match profile {
        DecodingProfile::Fast => DecodeParams {
            beam_size: 1,
            best_of: 1,
            temperature: "0.0",
            temperature_inc: None,
            no_speech_thold: None,
            entropy_thold: None,
            logprob_thold: None,
        },
        DecodingProfile::Balanced => DecodeParams {
            beam_size: 1,
            best_of: 1,
            temperature: "0.0",
            temperature_inc: Some("0.2"),
            no_speech_thold: Some("0.6"),
            entropy_thold: Some("2.4"),
            logprob_thold: Some("-1.0"),
        },
        DecodingProfile::AccurateBangla => DecodeParams {
            beam_size: 5,
            best_of: 5,
            temperature: "0.0",
            temperature_inc: Some("0.2"),
            no_speech_thold: Some("0.55"),
            entropy_thold: Some("2.2"),
            logprob_thold: Some("-0.9"),
        },
    };
    (profile, params)
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TranscriptionOutput {
    pub text: String,
    pub detected_language: Option<String>,
    pub provider_used: String,
}

fn min_valid_model_bytes(size_mb: u64) -> u64 {
    size_mb.saturating_mul(500_000).max(1024)
}

/// Curated open-source model catalog (HuggingFace GGML / ONNX / GGUF).
pub fn builtin_model_catalog(models_dir: &Path) -> Vec<ModelCatalogEntry> {
    let entries = vec![
        ModelCatalogEntry {
            id: "whisper-tiny-q5_1".into(),
            name: "Whisper Tiny (Quantized)".into(),
            kind: ModelKind::AsrWhisper,
            size_mb: 32,
            description: "Ultra-fast lightweight offline model ideal for older laptops & Android.".into(),
            download_url: "https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-tiny-q5_1.bin".into(),
            sha256: None,
            filename: "ggml-tiny-q5_1.bin".into(),
            installed: false,
            partial_bytes: 0,
            recommended: false,
        },
        ModelCatalogEntry {
            id: "whisper-base-q5_1".into(),
            name: "Whisper Base (Quantized)".into(),
            kind: ModelKind::AsrWhisper,
            size_mb: 60,
            description: "Balanced speed and accuracy for instant everyday voice dictation.".into(),
            download_url: "https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-base-q5_1.bin".into(),
            sha256: None,
            filename: "ggml-base-q5_1.bin".into(),
            installed: false,
            partial_bytes: 0,
            recommended: true,
        },
        ModelCatalogEntry {
            id: "whisper-small-q5_1".into(),
            name: "Whisper Small (Multilingual · Q5)".into(),
            kind: ModelKind::AsrWhisper,
            size_mb: 190,
            description: "High multilingual accuracy across 99+ languages (English + বাংলা Auto) with modest RAM.".into(),
            download_url: "https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-small-q5_1.bin".into(),
            sha256: None,
            filename: "ggml-small-q5_1.bin".into(),
            installed: false,
            partial_bytes: 0,
            recommended: false,
        },
        ModelCatalogEntry {
            id: "bangla-whisper-small-q5".into(),
            name: "Bangla Whisper Small (বাংলা Fine-Tuned · Q5)".into(),
            kind: ModelKind::AsrWhisper,
            size_mb: 175,
            description: "Fine-tuned specifically for natural বাংলা + English loanword speech on laptops & phones (~175 MB).".into(),
            download_url: "https://huggingface.co/tastudioby0mf99/tas-bangla-whisper/resolve/main/ggml-bangla-small-q5.bin".into(),
            sha256: None,
            filename: "ggml-bangla-small-q5.bin".into(),
            installed: false,
            partial_bytes: 0,
            recommended: true,
        },
        ModelCatalogEntry {
            id: "whisper-medium-q5_0".into(),
            name: "Whisper Medium (EN + বাংলা Bilingual · Q5)".into(),
            kind: ModelKind::AsrWhisper,
            size_mb: 514,
            description: "Strong balanced OpenAI Whisper Medium accuracy for mixed English + বাংলা dictation and videos (~514 MB).".into(),
            download_url: "https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-medium-q5_0.bin".into(),
            sha256: None,
            filename: "ggml-medium-q5_0.bin".into(),
            installed: false,
            partial_bytes: 0,
            recommended: false,
        },
        ModelCatalogEntry {
            id: "bangla-whisper-medium-q5".into(),
            name: "Bangla Whisper Medium (Tugstugi বাংলা · Q5)".into(),
            kind: ModelKind::AsrWhisper,
            size_mb: 539,
            description: "Industry-leading fine-tuned বাংলা Whisper Medium for crisp Bengali speech, accents & lectures (~539 MB).".into(),
            download_url: "https://huggingface.co/tastudioby0mf99/tas-bangla-whisper/resolve/main/ggml-bangla-medium-q5.bin".into(),
            sha256: None,
            filename: "ggml-bangla-medium-q5.bin".into(),
            installed: false,
            partial_bytes: 0,
            recommended: false,
        },
        ModelCatalogEntry {
            id: "bangla-whisper-medium-q6_k".into(),
            name: "Bangla Whisper Medium (বাংলা Fine-Tuned · Q6_K)".into(),
            kind: ModelKind::AsrWhisper,
            size_mb: 610,
            description: "Apache-2.0 fine-tuned বাংলা Whisper Medium (Q6_K) — best accuracy-per-byte for natural বাংলা & Banglish (~610 MB).".into(),
            download_url: "https://huggingface.co/SayedShaun/bengali-whisper-medium-ggml/resolve/main/ggml-model-q6_k.bin".into(),
            sha256: None,
            filename: "ggml-bangla-medium-q6_k.bin".into(),
            installed: false,
            partial_bytes: 0,
            recommended: true,
        },
        ModelCatalogEntry {
            id: "bangla-whisper-medium-q8_0".into(),
            name: "Bangla Whisper Medium (বাংলা Fine-Tuned · Q8_0)".into(),
            kind: ModelKind::AsrWhisper,
            size_mb: 786,
            description: "Apache-2.0 high-precision বাংলা Whisper Medium (Q8_0) for maximum offline Bengali accuracy (~786 MB).".into(),
            download_url: "https://huggingface.co/SayedShaun/bengali-whisper-medium-ggml/resolve/main/ggml-model-q8_0.bin".into(),
            sha256: None,
            filename: "ggml-bangla-medium-q8_0.bin".into(),
            installed: false,
            partial_bytes: 0,
            recommended: false,
        },
        ModelCatalogEntry {
            id: "whisper-large-v3-turbo-q5_0".into(),
            name: "Whisper Large v3 Turbo (Pro EN + বাংলা · Q5)".into(),
            kind: ModelKind::AsrWhisper,
            size_mb: 574,
            description: "Near-cloud accuracy for fast Banglish code-switching, technical terms, accents & meetings.".into(),
            download_url: "https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-large-v3-turbo-q5_0.bin".into(),
            sha256: None,
            filename: "ggml-large-v3-turbo-q5_0.bin".into(),
            installed: false,
            partial_bytes: 0,
            recommended: false,
        },
        ModelCatalogEntry {
            id: "silero-vad-v5".into(),
            name: "Silero VAD v5 (ONNX)".into(),
            kind: ModelKind::VadSilero,
            size_mb: 2,
            description: "Accurate voice activity detector for silence trimming and meetings.".into(),
            download_url: "https://github.com/snakers4/silero-vad/raw/master/src/silero_vad/data/silero_vad.onnx".into(),
            sha256: None,
            filename: "silero_vad.onnx".into(),
            installed: false,
            partial_bytes: 0,
            recommended: true,
        },
        ModelCatalogEntry {
            id: "qwen3-1.7b-instruct-q4".into(),
            name: "Qwen3 1.7B Instruct (GGUF · Bilingual EN + বাংলা)".into(),
            kind: ModelKind::LlmGguf,
            size_mb: 1056,
            description: "Next-gen fast bilingual local AI for fluent বাংলা & English Video Summaries, Polish & Command Mode (~1.05 GB).".into(),
            download_url: "https://huggingface.co/unsloth/Qwen3-1.7B-GGUF/resolve/main/Qwen3-1.7B-Q4_K_M.gguf".into(),
            sha256: None,
            filename: "Qwen3-1.7B-Q4_K_M.gguf".into(),
            installed: false,
            partial_bytes: 0,
            recommended: true,
        },
        ModelCatalogEntry {
            id: "gemma-3-4b-it-q4".into(),
            name: "Gemma 3 4B Instruct (GGUF · Pro EN + বাংলা)".into(),
            kind: ModelKind::LlmGguf,
            size_mb: 2374,
            description: "Google Gemma 3 4B for rich বাংলা & English meeting synthesis & rewrites on 8GB+ RAM PCs (~2.37 GB).".into(),
            download_url: "https://huggingface.co/unsloth/gemma-3-4b-it-GGUF/resolve/main/gemma-3-4b-it-Q4_K_M.gguf".into(),
            sha256: None,
            filename: "gemma-3-4b-it-Q4_K_M.gguf".into(),
            installed: false,
            partial_bytes: 0,
            recommended: false,
        },
        ModelCatalogEntry {
            id: "qwen2.5-0.5b-instruct-q4".into(),
            name: "Qwen 2.5 0.5B Instruct (GGUF · Ultra-Fast)".into(),
            kind: ModelKind::LlmGguf,
            size_mb: 469,
            description: "Compact local AI model (~469 MB) for fast offline summaries on low-RAM devices.".into(),
            download_url: "https://huggingface.co/Qwen/Qwen2.5-0.5B-Instruct-GGUF/resolve/main/qwen2.5-0.5b-instruct-q4_k_m.gguf".into(),
            sha256: None,
            filename: "qwen2.5-0.5b-instruct-q4_k_m.gguf".into(),
            installed: false,
            partial_bytes: 0,
            recommended: false,
        },
        ModelCatalogEntry {
            id: "qwen2.5-1.5b-instruct-q4".into(),
            name: "Qwen 2.5 1.5B Instruct (GGUF)".into(),
            kind: ModelKind::LlmGguf,
            size_mb: 986,
            description: "Balanced local AI model for English Command Mode, Polish Transforms, and Meeting/Video Summaries.".into(),
            download_url: "https://huggingface.co/Qwen/Qwen2.5-1.5B-Instruct-GGUF/resolve/main/qwen2.5-1.5b-instruct-q4_k_m.gguf".into(),
            sha256: None,
            filename: "qwen2.5-1.5b-instruct-q4_k_m.gguf".into(),
            installed: false,
            partial_bytes: 0,
            recommended: false,
        },
        ModelCatalogEntry {
            id: "llama3.2-1b-instruct-q4".into(),
            name: "Llama 3.2 1B Instruct (GGUF)".into(),
            kind: ModelKind::LlmGguf,
            size_mb: 770,
            description: "Meta Llama 3.2 lightweight local GGUF engine for fast PC summarization and note extraction.".into(),
            download_url: "https://huggingface.co/bartowski/Llama-3.2-1B-Instruct-GGUF/resolve/main/Llama-3.2-1B-Instruct-Q4_K_M.gguf".into(),
            sha256: None,
            filename: "Llama-3.2-1B-Instruct-Q4_K_M.gguf".into(),
            installed: false,
            partial_bytes: 0,
            recommended: false,
        },
        ModelCatalogEntry {
            id: "qwen2.5-3b-instruct-q4".into(),
            name: "Qwen 2.5 3B Instruct (GGUF · Pro)".into(),
            kind: ModelKind::LlmGguf,
            size_mb: 2007,
            description: "High-accuracy local summarizer and writer for long lectures, videos, and multi-speaker notes (8GB+ RAM PCs).".into(),
            download_url: "https://huggingface.co/Qwen/Qwen2.5-3B-Instruct-GGUF/resolve/main/qwen2.5-3b-instruct-q4_k_m.gguf".into(),
            sha256: None,
            filename: "qwen2.5-3b-instruct-q4_k_m.gguf".into(),
            installed: false,
            partial_bytes: 0,
            recommended: false,
        },
        ModelCatalogEntry {
            id: "llama3.2-3b-instruct-q4".into(),
            name: "Llama 3.2 3B Instruct (GGUF · Pro)".into(),
            kind: ModelKind::LlmGguf,
            size_mb: 1926,
            description: "Meta Llama 3.2 3B local model for multi-AI PC comparison, rich video notes, and structured summaries.".into(),
            download_url: "https://huggingface.co/bartowski/Llama-3.2-3B-Instruct-GGUF/resolve/main/Llama-3.2-3B-Instruct-Q4_K_M.gguf".into(),
            sha256: None,
            filename: "Llama-3.2-3B-Instruct-Q4_K_M.gguf".into(),
            installed: false,
            partial_bytes: 0,
            recommended: false,
        },
        ModelCatalogEntry {
            id: "multilingual-e5-small-q8".into(),
            name: "Multilingual E5 Small (Semantic Search · Q8)".into(),
            kind: ModelKind::Embedding,
            size_mb: 126,
            description: "Powers offline semantic search (Knowledge Base) across বাংলা & English.".into(),
            download_url: "https://huggingface.co/keisuke-miyako/multilingual-e5-small-gguf-q8_0/resolve/main/multilingual-e5-small-Q8_0.gguf".into(),
            sha256: None,
            filename: "multilingual-e5-small-Q8_0.gguf".into(),
            installed: false,
            partial_bytes: 0,
            recommended: false,
        },
    ];

    entries
        .into_iter()
        .map(|mut e| {
            let full_path = models_dir.join(&e.filename);
            let min_bytes = min_valid_model_bytes(e.size_mb);
            let file_len = std::fs::metadata(&full_path).map(|m| m.len()).unwrap_or(0);
            e.installed = full_path.exists() && file_len >= min_bytes;
            e.partial_bytes = if e.installed {
                file_len
            } else {
                std::fs::metadata(models_dir.join(format!("{}.part", e.filename)))
                    .map(|m| m.len())
                    .unwrap_or(0)
            };
            e
        })
        .collect()
}

pub fn resolve_model_path(models_dir: &Path, model_id: &str) -> Option<PathBuf> {
    let catalog = builtin_model_catalog(models_dir);
    let entry = catalog.into_iter().find(|m| m.id == model_id)?;
    if !entry.installed {
        return None;
    }
    let path = models_dir.join(entry.filename);
    if path.exists() {
        Some(path)
    } else {
        None
    }
}

/// How many full passes over the mirror list we make before giving up.
const DOWNLOAD_ATTEMPTS: usize = 5;
/// Emit progress at most every 256 KiB so the WebView is not flooded.
const PROGRESS_STEP_BYTES: u64 = 256 * 1024;
/// Guard against silent mobile / Wi-Fi socket stalls between HTTP chunks.
const CHUNK_READ_TIMEOUT: Duration = Duration::from_secs(25);
/// Chunk buffer size for streaming SHA-256 verification (1 MiB keeps RAM flat on 2.4 GB models).
const SHA256_BUF_BYTES: usize = 1024 * 1024;

fn storage_err(e: std::io::Error) -> LocalFlowError {
    LocalFlowError::Storage(e.to_string())
}

fn build_http_client() -> Result<reqwest::Client> {
    reqwest::Client::builder()
        .user_agent(concat!(
            "LocalFlow/",
            env!("CARGO_PKG_VERSION"),
            " (+https://github.com/Sami12901/local-flow)"
        ))
        .connect_timeout(Duration::from_secs(20))
        .tcp_keepalive(Duration::from_secs(15))
        .redirect(reqwest::redirect::Policy::limited(10))
        .build()
        .map_err(|e| LocalFlowError::Network(e.to_string()))
}

/// Primary URL first, then known read-through mirrors (hf-mirror mirrors huggingface.co
/// exactly, which keeps China/ISP-throttled links working).
fn candidate_urls(primary: &str) -> Vec<String> {
    let mut urls = vec![primary.trim().to_string()];
    if primary.contains("keisuke-miyako/multilingual-e5-small-gguf-q8_0") {
        urls.push("https://huggingface.co/cstr/multilingual-e5-small-GGUF/resolve/main/multilingual-e5-small-q8_0.gguf".to_string());
    }
    if primary.contains("huggingface.co") {
        urls.push(primary.replace("huggingface.co", "hf-mirror.com"));
    }
    urls.dedup();
    urls
}

fn parse_content_range_total(value: &str) -> Option<u64> {
    value.rsplit('/').next()?.trim().parse::<u64>().ok()
}

fn extract_strong_etag(headers: &reqwest::header::HeaderMap) -> Option<String> {
    let raw = headers.get(reqwest::header::ETAG)?.to_str().ok()?.trim();
    if raw.is_empty() || raw.starts_with("W/") || raw.starts_with("w/") {
        return None;
    }
    Some(raw.to_string())
}

#[derive(Debug, Default, Clone, Serialize, Deserialize)]
struct PartMeta {
    url: String,
    etag: Option<String>,
}

fn part_meta_path(part_path: &Path) -> PathBuf {
    PathBuf::from(format!("{}.meta", part_path.display()))
}

async fn load_part_meta(part_path: &Path) -> Option<PartMeta> {
    let bytes = tokio::fs::read(part_meta_path(part_path)).await.ok()?;
    serde_json::from_slice(&bytes).ok()
}

async fn save_part_meta(part_path: &Path, meta: &PartMeta) {
    if let Ok(json) = serde_json::to_vec(meta) {
        let _ = tokio::fs::write(part_meta_path(part_path), json).await;
    }
}

async fn clear_part_and_meta(part_path: &Path) {
    let _ = tokio::fs::remove_file(part_path).await;
    let _ = tokio::fs::remove_file(part_meta_path(part_path)).await;
}

/// Stream-hash a downloaded file in 1 MiB chunks without loading the whole file into RAM.
async fn verify_file_sha256_streaming(path: &Path, expected_hex: &str) -> Result<bool> {
    let owned_path = path.to_path_buf();
    let expected = expected_hex.trim().to_string();
    tokio::task::spawn_blocking(move || -> Result<bool> {
        let file = std::fs::File::open(&owned_path).map_err(storage_err)?;
        let mut reader = BufReader::with_capacity(SHA256_BUF_BYTES, file);
        let mut hasher = Sha256::new();
        let mut buf = vec![0u8; SHA256_BUF_BYTES];
        loop {
            let n = reader.read(&mut buf).map_err(storage_err)?;
            if n == 0 {
                break;
            }
            hasher.update(&buf[..n]);
        }
        let digest = hex::encode(hasher.finalize());
        Ok(digest.eq_ignore_ascii_case(&expected))
    })
    .await
    .map_err(|e| LocalFlowError::Storage(e.to_string()))?
}

/// Download (or resume) one catalog model.
///
/// * resumes from an existing `*.part` file with an HTTP `Range` + `If-Range` / `ETag` guard,
/// * retries with backoff and falls back to mirrors,
/// * reports `(downloaded_bytes, total_bytes)` throttled progress,
/// * honours a cancellation token between every chunk,
/// * verifies size and streaming SHA-256 before the atomic rename.
pub async fn download_model_resumable<F>(
    models_dir: &Path,
    model_id: &str,
    cancel: Arc<AtomicBool>,
    mut on_progress: F,
) -> Result<PathBuf>
where
    F: FnMut(u64, u64) + Send,
{
    let entry = builtin_model_catalog(models_dir)
        .into_iter()
        .find(|m| m.id == model_id)
        .ok_or_else(|| LocalFlowError::Asr(format!("Unknown model id: {model_id}")))?;

    tokio::fs::create_dir_all(models_dir)
        .await
        .map_err(storage_err)?;

    let final_path = models_dir.join(&entry.filename);
    let part_path = models_dir.join(format!("{}.part", entry.filename));
    let estimated_total = entry.size_mb.saturating_mul(1024 * 1024);
    let min_bytes = min_valid_model_bytes(entry.size_mb);

    // Already complete and passes minimum size floor? Then there is nothing to do.
    if final_path.exists() {
        let size = tokio::fs::metadata(&final_path)
            .await
            .map(|m| m.len())
            .unwrap_or(0);
        if size >= min_bytes {
            on_progress(size, size);
            return Ok(final_path);
        }
        let _ = tokio::fs::remove_file(&final_path).await;
    }

    let urls = candidate_urls(&entry.download_url);
    download_urls_resumable(
        &entry.name,
        &entry.filename,
        &urls,
        &final_path,
        &part_path,
        estimated_total,
        entry.sha256.as_deref(),
        cancel,
        on_progress,
    )
    .await?;

    #[cfg(all(not(feature = "local-whisper"), target_os = "windows"))]
    if matches!(entry.kind, ModelKind::AsrWhisper) {
        let _ = bootstrap_windows_whisper_bins(models_dir).await;
    }
    Ok(final_path)
}

#[allow(clippy::too_many_arguments)]
async fn download_urls_resumable<F>(
    display_name: &str,
    filename: &str,
    urls: &[String],
    final_path: &Path,
    part_path: &Path,
    estimated_total: u64,
    expected_sha256: Option<&str>,
    cancel: Arc<AtomicBool>,
    mut on_progress: F,
) -> Result<()>
where
    F: FnMut(u64, u64) + Send,
{
    let client = build_http_client()?;
    let mut last_error = String::from("could not start the transfer");
    let mut part_meta = load_part_meta(part_path).await;

    for attempt in 0..DOWNLOAD_ATTEMPTS {
        for url in urls {
            if cancel.load(Ordering::SeqCst) {
                return Err(LocalFlowError::Asr("Download cancelled".into()));
            }

            let mut existing = tokio::fs::metadata(part_path)
                .await
                .map(|m| m.len())
                .unwrap_or(0);

            // Only resume a `.part` across a different mirror if we have a strong ETag to validate it.
            let switching_mirror = part_meta.as_ref().map(|m| m.url != *url).unwrap_or(false);
            let can_range_resume = if existing == 0 {
                false
            } else if switching_mirror {
                part_meta.as_ref().and_then(|m| m.etag.as_deref()).is_some()
                    && !url.contains("cstr/multilingual-e5-small-GGUF")
            } else {
                true
            };

            let mut request = client.get(url);
            if can_range_resume {
                request = request.header(reqwest::header::RANGE, format!("bytes={existing}-"));
                if let Some(etag) = part_meta.as_ref().and_then(|m| m.etag.as_deref()) {
                    request = request.header(reqwest::header::IF_RANGE, etag);
                }
            }

            let resp = match request.send().await {
                Ok(r) => r,
                Err(e) => {
                    last_error = format!("{url}: {e}");
                    continue;
                }
            };

            if resp.status() == reqwest::StatusCode::RANGE_NOT_SATISFIABLE {
                // Corrupt or oversized `.part` past remote EOF: discard it and retry from 0.
                clear_part_and_meta(part_path).await;
                part_meta = None;
                last_error = format!("{url}: HTTP 416 (reset partial cache)");
                continue;
            }

            let mut resuming =
                can_range_resume && resp.status() == reqwest::StatusCode::PARTIAL_CONTENT;
            if !(resp.status().is_success()
                || resp.status() == reqwest::StatusCode::PARTIAL_CONTENT)
            {
                last_error = format!("{url}: HTTP {}", resp.status());
                continue;
            }

            let resp_etag = extract_strong_etag(resp.headers());
            if resuming && switching_mirror {
                let saved_etag = part_meta.as_ref().and_then(|m| m.etag.as_deref());
                match (saved_etag, resp_etag.as_deref()) {
                    (Some(a), Some(b)) if a == b => {}
                    _ => {
                        // Mirror ETag does not match existing `.part` — discard and restart cleanly.
                        clear_part_and_meta(part_path).await;
                        part_meta = None;
                        last_error =
                            format!("{url}: ETag mismatch across mirrors — reset partial cache");
                        resuming = false;
                        continue;
                    }
                }
            }

            if !resuming {
                existing = 0;
                let meta = PartMeta {
                    url: url.clone(),
                    etag: resp_etag.clone(),
                };
                save_part_meta(part_path, &meta).await;
                part_meta = Some(meta);
            } else if part_meta.is_none()
                || (resp_etag.is_some()
                    && part_meta.as_ref().and_then(|m| m.etag.as_ref()).is_none())
            {
                let meta = PartMeta {
                    url: url.clone(),
                    etag: resp_etag.clone(),
                };
                save_part_meta(part_path, &meta).await;
                part_meta = Some(meta);
            }

            let known_total = if resuming {
                resp.headers()
                    .get(reqwest::header::CONTENT_RANGE)
                    .and_then(|v| v.to_str().ok())
                    .and_then(parse_content_range_total)
            } else {
                resp.content_length()
            };
            let display_total = known_total.unwrap_or(estimated_total.max(existing));

            let mut file = match tokio::fs::OpenOptions::new()
                .create(true)
                .write(true)
                .append(resuming)
                .truncate(!resuming)
                .open(&part_path)
                .await
            {
                Ok(f) => f,
                Err(e) => return Err(storage_err(e)),
            };

            let mut downloaded = existing;
            let mut last_report = downloaded;
            on_progress(downloaded, display_total.max(downloaded));

            let mut stream = resp;
            let mut stream_eof = false;
            let mut attempt_error_recorded = false;
            loop {
                if cancel.load(Ordering::SeqCst) {
                    let _ = file.flush().await;
                    return Err(LocalFlowError::Asr("Download cancelled".into()));
                }
                match tokio::time::timeout(CHUNK_READ_TIMEOUT, stream.chunk()).await {
                    Ok(Ok(Some(chunk))) => {
                        file.write_all(&chunk).await.map_err(storage_err)?;
                        downloaded += chunk.len() as u64;
                        if downloaded - last_report >= PROGRESS_STEP_BYTES {
                            last_report = downloaded;
                            on_progress(downloaded, display_total.max(downloaded));
                        }
                    }
                    Ok(Ok(None)) => {
                        stream_eof = true;
                        break;
                    }
                    // Transport hiccup or timeout: keep bytes in `.part`, next pass resumes.
                    Ok(Err(e)) => {
                        last_error = format!("{url}: stream error ({e})");
                        attempt_error_recorded = true;
                        break;
                    }
                    Err(_) => {
                        last_error = format!(
                            "{url}: socket stalled for {}s — resuming",
                            CHUNK_READ_TIMEOUT.as_secs()
                        );
                        attempt_error_recorded = true;
                        break;
                    }
                }
            }
            let _ = file.flush().await;
            drop(file);

            let have = tokio::fs::metadata(&part_path)
                .await
                .map(|m| m.len())
                .unwrap_or(0);

            let complete = match known_total {
                Some(total) if total > 0 && have > total => {
                    clear_part_and_meta(part_path).await;
                    part_meta = None;
                    last_error = format!("{url}: oversize partial ({have} > {total}) — reset");
                    continue;
                }
                Some(total) if total > 0 => have >= total,
                _ => stream_eof && have > 0 && have >= (estimated_total / 2).max(1024),
            };

            if !complete {
                if !attempt_error_recorded {
                    last_error = format!(
                        "{url}: incomplete transfer ({have} of {display_total} bytes) — will resume"
                    );
                }
                continue;
            }

            if let Some(expected) = expected_sha256 {
                let ok = verify_file_sha256_streaming(part_path, expected).await?;
                if !ok {
                    clear_part_and_meta(part_path).await;
                    part_meta = None;
                    last_error = format!("{filename}: checksum mismatch");
                    continue;
                }
            }

            on_progress(have, have);
            tokio::fs::rename(part_path, final_path)
                .await
                .map_err(storage_err)?;
            let _ = tokio::fs::remove_file(part_meta_path(part_path)).await;
            return Ok(());
        }

        if attempt + 1 < DOWNLOAD_ATTEMPTS {
            let backoff = Duration::from_millis(750 * (1u64 << attempt).min(8));
            tokio::time::sleep(backoff).await;
        }
    }

    Err(LocalFlowError::Network(format!(
        "Could not download '{display_name}' after {DOWNLOAD_ATTEMPTS} attempts. Last error → {last_error}. \
         Partial data is kept in {} and the download resumes where it stopped.",
        part_path.display()
    )))
}

/// Backwards-compatible wrapper (no cancellation) used by older call sites & tests.
pub async fn download_model_with_progress<F>(
    models_dir: &Path,
    model_id: &str,
    on_progress: F,
) -> Result<PathBuf>
where
    F: FnMut(u64, u64) + Send,
{
    download_model_resumable(
        models_dir,
        model_id,
        Arc::new(AtomicBool::new(false)),
        on_progress,
    )
    .await
}

/// Delete a downloaded model (and any partial/meta file) and stop the warm whisper server
/// if it is currently holding that model open.
pub async fn delete_model(models_dir: &Path, model_id: &str) -> Result<()> {
    let entry = builtin_model_catalog(models_dir)
        .into_iter()
        .find(|m| m.id == model_id)
        .ok_or_else(|| LocalFlowError::Asr(format!("Unknown model id: {model_id}")))?;
    let model_path = models_dir.join(&entry.filename);

    #[cfg(all(not(feature = "local-whisper"), not(target_os = "android")))]
    stop_warm_whisper_server_if_model(&model_path).await;

    let part_path = models_dir.join(format!("{}.part", entry.filename));
    for path in [model_path, part_meta_path(&part_path), part_path] {
        if path.exists() {
            tokio::fs::remove_file(&path).await.map_err(storage_err)?;
        }
    }
    Ok(())
}

/// Optimal multi-core thread count for fast CPU Whisper/Llama decoding.
pub fn optimal_cpu_threads() -> usize {
    std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(4)
        .saturating_sub(1)
        .clamp(1, 10)
}

/// Pre-warm the configured local Whisper model in background RAM so first dictation has low latency.
pub async fn prewarm_local_asr(models_dir: &Path, model_id: &str, use_gpu: bool) {
    #[cfg(all(not(feature = "local-whisper"), not(target_os = "android")))]
    {
        if let Some(model_path) = resolve_model_path(models_dir, model_id) {
            let vad_model = resolve_silero_vad_path(models_dir);
            let (_, params) = resolve_decode_params(DecodingProfile::Balanced, model_id, &[]);
            let cfg = WarmServerConfig {
                model_path,
                beam_size: params.beam_size,
                best_of: params.best_of,
                vad_model_path: vad_model,
                use_gpu,
            };
            let _ = prewarm_whisper_server(models_dir, cfg).await;
        }
    }
    #[cfg(all(not(feature = "local-whisper"), target_os = "android"))]
    {
        let _ = use_gpu;
        if let Some(model_path) = resolve_model_path(models_dir, model_id) {
            let _ = tokio::task::spawn_blocking(move || prewarm_android_whisper(&model_path)).await;
        }
    }
    #[cfg(feature = "local-whisper")]
    let _ = (models_dir, model_id, use_gpu);
}

fn resolve_silero_vad_path(models_dir: &Path) -> Option<PathBuf> {
    let p = models_dir.join("silero_vad.onnx");
    let size = std::fs::metadata(&p).map(|m| m.len()).unwrap_or(0);
    if p.exists() && size >= 100_000 {
        Some(p)
    } else {
        None
    }
}

/// Transcribe 16 kHz mono f32 audio using the configured ASR engine.
pub async fn transcribe_audio(
    provider: &AsrProviderConfig,
    models_dir: &Path,
    samples_16k: &[f32],
    selected_languages: &[String],
    dictionary_terms: &[String],
) -> Result<TranscriptionOutput> {
    transcribe_audio_with_options(
        provider,
        models_dir,
        samples_16k,
        selected_languages,
        dictionary_terms,
        TranscribeOptions::default(),
    )
    .await
}

/// Transcribe 16 kHz mono f32 audio with explicit decoding profile and server VAD options.
pub async fn transcribe_audio_with_options(
    provider: &AsrProviderConfig,
    models_dir: &Path,
    samples_16k: &[f32],
    selected_languages: &[String],
    dictionary_terms: &[String],
    options: TranscribeOptions,
) -> Result<TranscriptionOutput> {
    // Run adaptive VAD BEFORE the minimum-length check so silence / steady hiss exits early
    // with zero AGC blow-up and zero Whisper hallucination.
    let trimmed_samples = trim_silence_adaptive_16k(samples_16k);
    if trimmed_samples.is_empty() || trimmed_samples.len() < 1600 {
        return Ok(TranscriptionOutput {
            text: String::new(),
            detected_language: selected_languages.first().cloned(),
            provider_used: "empty".to_string(),
        });
    }

    let agc_samples = normalize_whisper_agc(&trimmed_samples);
    let normalized_langs: Vec<String> = selected_languages
        .iter()
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| !s.is_empty())
        .collect();
    // Cloud APIs (OpenAI/Groq/Deepgram) auto-detect when `language` is omitted;
    // local whisper.cpp / whisper-cli MUST receive explicit `"auto"` or else it defaults to `"en"`.
    let cloud_lang_hint = if normalized_langs.len() == 1 && normalized_langs[0] != "auto" {
        Some(normalized_langs[0].as_str())
    } else {
        None
    };
    let mut local_whisper_lang = if normalized_langs.len() == 1 && normalized_langs[0] != "auto" {
        Some(normalized_langs[0].as_str())
    } else {
        Some("auto")
    };

    match provider {
        AsrProviderConfig::LocalWhisper { model_id, use_gpu } => {
            if model_id.starts_with("bangla-whisper") && local_whisper_lang == Some("auto") {
                // Fine-tuned Bangla checkpoints decode Bangla + English loanwords cleanly under `bn`.
                local_whisper_lang = Some("bn");
            }
            let model_path = resolve_model_path(models_dir, model_id).ok_or_else(|| {
                LocalFlowError::Asr(format!(
                    "Model '{model_id}' is not downloaded yet. Open Settings -> Models to download it."
                ))
            })?;
            let initial_prompt = build_initial_prompt_for_context(
                dictionary_terms,
                selected_languages,
                Some(model_id.as_str()),
            );
            let (_, decode_params) =
                resolve_decode_params(options.profile, model_id, &normalized_langs);
            let vad_model_path = if options.enable_vad_server {
                resolve_silero_vad_path(models_dir)
            } else {
                None
            };
            run_local_whisper(
                models_dir,
                &model_path,
                &agc_samples,
                local_whisper_lang,
                &initial_prompt,
                *use_gpu,
                decode_params,
                vad_model_path.as_deref(),
            )
            .await
        }
        AsrProviderConfig::LocalOnnx { model_id } => Err(LocalFlowError::Asr(format!(
            "ONNX model '{model_id}' requires selecting a downloaded Whisper GGML model or BYOK endpoint in this build."
        ))),
        AsrProviderConfig::ByokOpenAiCompatible {
            provider_name,
            endpoint,
            model,
            api_key,
        } => {
            if api_key.trim().is_empty() {
                return Err(LocalFlowError::Config(format!(
                    "{provider_name} API key is empty"
                )));
            }
            let initial_prompt =
                build_initial_prompt_for_context(dictionary_terms, selected_languages, None);
            let wav = encode_wav_16k(&agc_samples)?;
            let url = format!("{}/audio/transcriptions", endpoint.trim_end_matches('/'));
            let file_part = Part::bytes(wav)
                .file_name("audio.wav")
                .mime_str("audio/wav")
                .map_err(|e| LocalFlowError::Asr(e.to_string()))?;

            let mut form = Form::new()
                .part("file", file_part)
                .text("model", model.clone())
                .text("response_format", "verbose_json");
            if let Some(lang) = cloud_lang_hint {
                form = form.text("language", lang.to_string());
            }
            if !initial_prompt.is_empty() {
                form = form.text("prompt", initial_prompt);
            }

            let resp = ASR_HTTP_CLIENT
                .post(&url)
                .timeout(BYOK_HTTP_TIMEOUT)
                .bearer_auth(api_key.trim())
                .multipart(form)
                .send()
                .await
                .map_err(|e| {
                    LocalFlowError::Network(redact_asr_secret(&e.without_url().to_string(), api_key))
                })?;

            if !resp.status().is_success() {
                let status = resp.status();
                let body = resp.text().await.unwrap_or_default();
                return Err(LocalFlowError::Network(format!(
                    "{provider_name} ASR error ({status}): {}",
                    redact_asr_secret(&body, api_key)
                )));
            }

            #[derive(Deserialize)]
            struct OpenAiResp {
                text: String,
                language: Option<String>,
            }
            let parsed: OpenAiResp = resp
                .json()
                .await
                .map_err(|e| LocalFlowError::Asr(e.to_string()))?;
            let detected = parsed
                .language
                .or_else(|| detect_text_language(&parsed.text));
            Ok(TranscriptionOutput {
                text: parsed.text.trim().to_string(),
                detected_language: detected,
                provider_used: provider_name.clone(),
            })
        }
        AsrProviderConfig::ByokDeepgram { api_key, model } => {
            if api_key.trim().is_empty() {
                return Err(LocalFlowError::Config("Deepgram API key is empty".into()));
            }
            let wav = encode_wav_16k(&agc_samples)?;
            let url = build_deepgram_url(model, cloud_lang_hint, dictionary_terms);
            let resp = ASR_HTTP_CLIENT
                .post(&url)
                .timeout(BYOK_HTTP_TIMEOUT)
                .header("Authorization", format!("Token {}", api_key.trim()))
                .header("Content-Type", "audio/wav")
                .body(wav)
                .send()
                .await
                .map_err(|e| {
                    LocalFlowError::Network(redact_asr_secret(&e.without_url().to_string(), api_key))
                })?;
            if !resp.status().is_success() {
                let body = resp.text().await.unwrap_or_default();
                return Err(LocalFlowError::Network(format!(
                    "Deepgram error: {}",
                    redact_asr_secret(&body, api_key)
                )));
            }
            let json: serde_json::Value = resp
                .json()
                .await
                .map_err(|e| LocalFlowError::Asr(e.to_string()))?;
            let text = json["results"]["channels"][0]["alternatives"][0]["transcript"]
                .as_str()
                .unwrap_or("")
                .trim()
                .to_string();
            let detected = json["results"]["channels"][0]["detected_language"]
                .as_str()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
                .or_else(|| detect_text_language(&text));
            Ok(TranscriptionOutput {
                text,
                detected_language: detected,
                provider_used: "Deepgram".to_string(),
            })
        }
    }
}

/// RFC 3986 percent-encoder for URL query parameter values (UTF-8 safe).
pub fn url_encode_query_value(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for &b in value.as_bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            const HEX: &[u8; 16] = b"0123456789ABCDEF";
            out.push('%');
            out.push(HEX[(b >> 4) as usize] as char);
            out.push(HEX[(b & 0x0F) as usize] as char);
        }
    }
    out
}

fn build_deepgram_url(
    model: &str,
    cloud_lang_hint: Option<&str>,
    dictionary_terms: &[String],
) -> String {
    let mut url = format!(
        "https://api.deepgram.com/v1/listen?model={}&smart_format=true",
        url_encode_query_value(model.trim())
    );
    if let Some(lang) = cloud_lang_hint {
        url.push_str("&language=");
        url.push_str(&url_encode_query_value(lang.trim()));
    } else {
        url.push_str("&detect_language=true");
    }
    let param = if model.to_ascii_lowercase().contains("nova-3") {
        "keyterm"
    } else {
        "keywords"
    };
    for term in dictionary_terms
        .iter()
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .take(40)
    {
        let encoded = url_encode_query_value(term);
        let piece_len = 1 + param.len() + 1 + encoded.len();
        if url.len() + piece_len > 3_500 {
            break;
        }
        url.push('&');
        url.push_str(param);
        url.push('=');
        url.push_str(&encoded);
    }
    url
}

fn redact_asr_secret(msg: &str, secret: &str) -> String {
    let trimmed = secret.trim();
    if trimmed.is_empty() {
        return msg.to_string();
    }
    msg.replace(trimmed, "[REDACTED]")
}

fn is_bengali_char(c: char) -> bool {
    matches!(c, '\u{0980}'..='\u{09E5}' | '\u{09F0}'..='\u{09FF}')
}

/// Conservative Whisper BPE token count estimate (counts Bengali codepoints heavily so prompts
/// never silently overflow Whisper's ~224-token conditioning window).
pub fn estimate_whisper_tokens(text: &str) -> usize {
    let mut tokens = 0usize;
    let mut ascii_word_len = 0usize;
    for ch in text.chars() {
        if ch.is_ascii_alphanumeric() {
            ascii_word_len += 1;
        } else {
            if ascii_word_len > 0 {
                tokens += ascii_word_len.div_ceil(4).max(1);
                ascii_word_len = 0;
            }
            if is_bengali_char(ch) {
                tokens += 2;
            } else if ch.is_whitespace() {
                // Whitespace is typically merged into the adjacent BPE token.
            } else {
                tokens += 1;
            }
        }
    }
    if ascii_word_len > 0 {
        tokens += ascii_word_len.div_ceil(4).max(1);
    }
    tokens
}

pub fn build_initial_prompt(dictionary_terms: &[String]) -> String {
    build_initial_prompt_for_languages(dictionary_terms, &[])
}

/// Builds Whisper's conditioning prompt without model context.
pub fn build_initial_prompt_for_languages(
    dictionary_terms: &[String],
    selected_languages: &[String],
) -> String {
    build_initial_prompt_for_context(dictionary_terms, selected_languages, None)
}

/// Builds Whisper's conditioning prompt within `MAX_PROMPT_TOKEN_BUDGET` (~180 tokens).
///
/// Only injects the Bengali script anchor when Bengali (`bn`/`ben`) is explicitly requested,
/// or when `auto` is paired with a fine-tuned Bengali model or Bengali vocabulary terms —
/// preventing unwanted Bengali bias during pure English dictation.
pub fn build_initial_prompt_for_context(
    dictionary_terms: &[String],
    selected_languages: &[String],
    model_id: Option<&str>,
) -> String {
    let has_explicit_bn = selected_languages
        .iter()
        .any(|l| matches!(l.trim().to_ascii_lowercase().as_str(), "bn" | "ben"));
    let has_auto = selected_languages
        .iter()
        .any(|l| l.trim().eq_ignore_ascii_case("auto"));
    let is_bn_model = model_id
        .map(|id| id.starts_with("bangla-whisper"))
        .unwrap_or(false);
    let has_bn_vocab = dictionary_terms
        .iter()
        .any(|t| t.chars().any(is_bengali_char));
    let inject_bn_anchor = has_explicit_bn || (has_auto && (is_bn_model || has_bn_vocab));

    let mut prompt = String::new();
    let mut used_tokens = 0usize;

    if inject_bn_anchor {
        let anchor = "বাংলা এবং English মিশ্র কথোপকথন। হ্যালো, প্রজেক্ট, মিটিং।";
        used_tokens += estimate_whisper_tokens(anchor);
        prompt.push_str(anchor);
    }

    let vocab_prefix = if prompt.is_empty() {
        "Custom vocabulary: "
    } else {
        " Custom vocabulary: "
    };
    let prefix_tokens = estimate_whisper_tokens(vocab_prefix);
    let mut added_terms: Vec<&str> = Vec::new();
    let mut running_tokens = used_tokens + prefix_tokens + 1; // +1 for trailing '.'

    for term in dictionary_terms
        .iter()
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .take(200)
    {
        let sep_tokens = if added_terms.is_empty() { 0 } else { 1 };
        let term_tokens = estimate_whisper_tokens(term) + sep_tokens;
        if running_tokens + term_tokens > MAX_PROMPT_TOKEN_BUDGET {
            break;
        }
        running_tokens += term_tokens;
        added_terms.push(term);
    }

    if !added_terms.is_empty() {
        prompt.push_str(vocab_prefix);
        prompt.push_str(&added_terms.join(", "));
        prompt.push('.');
    }

    prompt
}

/// Ratio of Bengali Unicode script codepoints to total alphabetic/script codepoints.
pub fn bengali_script_ratio(text: &str) -> f32 {
    let mut bn = 0usize;
    let mut total = 0usize;
    for ch in text.chars() {
        if is_bengali_char(ch) {
            bn += 1;
            total += 1;
        } else if ch.is_alphabetic() {
            total += 1;
        }
    }
    if total == 0 {
        0.0
    } else {
        bn as f32 / total as f32
    }
}

/// Detect text language using Bengali script ratio before falling back to `whatlang`.
///
/// - `>= 25%` Bengali codepoints -> `"bn"`
/// - `>= 8%` Bengali codepoints (mixed Banglish) -> `"bn"`
/// - `< 8%` -> `whatlang` (so English prose merely mentioning a Bengali word isn't forced `"bn"`).
pub fn detect_text_language(text: &str) -> Option<String> {
    let bn_ratio = bengali_script_ratio(text);
    if bn_ratio >= 0.25 || bn_ratio >= 0.08 {
        return Some("bn".to_string());
    }
    whatlang::detect(text).map(|info| info.lang().code().to_string())
}

/// Shut down any running warm `whisper-server` child cleanly (safe to call on app exit).
pub async fn shutdown_warm_whisper_server() {
    #[cfg(all(not(feature = "local-whisper"), not(target_os = "android")))]
    {
        if let Some(mutex) = WARM_WHISPER_SERVER.get() {
            let mut guard = mutex.lock().await;
            if let Some(mut srv) = guard.take() {
                srv.shutdown();
            }
        }
    }
}

#[cfg(feature = "local-whisper")]
async fn run_local_whisper(
    _models_dir: &Path,
    model_path: &Path,
    samples_16k: &[f32],
    lang_hint: Option<&str>,
    initial_prompt: &str,
    use_gpu: bool,
    decode_params: DecodeParams,
    _vad_model_path: Option<&Path>,
) -> Result<TranscriptionOutput> {
    let path = model_path.to_path_buf();
    let audio = samples_16k.to_vec();
    let lang = lang_hint.map(str::to_string);
    let prompt = initial_prompt.to_string();
    let n_threads = optimal_cpu_threads() as i32;

    tokio::task::spawn_blocking(move || {
        let mut ctx_params = whisper_rs::WhisperContextParameters::default();
        ctx_params.use_gpu(use_gpu);
        let ctx = whisper_rs::WhisperContext::new_with_params(
            path.to_str().unwrap_or_default(),
            ctx_params,
        )
        .map_err(|e| LocalFlowError::Asr(e.to_string()))?;
        let mut state = ctx
            .create_state()
            .map_err(|e| LocalFlowError::Asr(e.to_string()))?;
        let strategy = if decode_params.beam_size <= 1 {
            whisper_rs::SamplingStrategy::Greedy {
                best_of: decode_params.best_of as i32,
            }
        } else {
            whisper_rs::SamplingStrategy::BeamSearch {
                beam_size: decode_params.beam_size as i32,
                patience: -1.0,
            }
        };
        let mut params = whisper_rs::FullParams::new(strategy);
        params.set_n_threads(n_threads);
        params.set_language(lang.as_deref());
        if !prompt.is_empty() {
            params.set_initial_prompt(&prompt);
        }
        params.set_print_progress(false);
        params.set_print_realtime(false);
        params.set_print_special(false);
        state
            .full(params, &audio)
            .map_err(|e| LocalFlowError::Asr(e.to_string()))?;

        let n = state
            .full_n_segments()
            .map_err(|e| LocalFlowError::Asr(e.to_string()))?;
        let mut out = String::new();
        for i in 0..n {
            if let Ok(seg) = state.full_get_segment_text(i) {
                out.push_str(&seg);
            }
        }
        let trimmed = out.trim().to_string();
        let detected = detect_text_language(&trimmed).or(lang);
        Ok(TranscriptionOutput {
            text: trimmed,
            detected_language: detected,
            provider_used: "Local Whisper".to_string(),
        })
    })
    .await
    .map_err(|e| LocalFlowError::Asr(e.to_string()))?
}

#[cfg(all(not(feature = "local-whisper"), target_os = "android"))]
static ANDROID_WHISPER_LIB: std::sync::OnceLock<std::result::Result<libloading::Library, String>> =
    std::sync::OnceLock::new();

#[cfg(all(not(feature = "local-whisper"), target_os = "android"))]
fn android_whisper_library() -> Result<&'static libloading::Library> {
    let res = ANDROID_WHISPER_LIB.get_or_init(|| {
        unsafe { libloading::Library::new("libwhisper_lf.so") }
            .map_err(|e| format!("Native Android Whisper engine not loaded: {e}"))
    });
    match res {
        Ok(lib) => Ok(lib),
        Err(msg) => Err(LocalFlowError::Asr(msg.clone())),
    }
}

#[cfg(all(not(feature = "local-whisper"), target_os = "android"))]
fn prewarm_android_whisper(model_path: &Path) {
    use std::ffi::CString;
    use std::os::raw::{c_char, c_int};
    let Ok(lib) = android_whisper_library() else {
        return;
    };
    let Ok(model_c) = CString::new(model_path.to_string_lossy().as_bytes()) else {
        return;
    };
    if let Ok(prewarm_fn) =
        unsafe { lib.get::<unsafe extern "C" fn(*const c_char) -> c_int>(b"lf_whisper_prewarm\0") }
    {
        unsafe {
            let _ = prewarm_fn(model_c.as_ptr());
        }
    }
}

#[cfg(all(not(feature = "local-whisper"), target_os = "android"))]
async fn run_local_whisper(
    _models_dir: &Path,
    model_path: &Path,
    samples_16k: &[f32],
    lang_hint: Option<&str>,
    initial_prompt: &str,
    _use_gpu: bool,
    _decode_params: DecodeParams,
    _vad_model_path: Option<&Path>,
) -> Result<TranscriptionOutput> {
    use std::ffi::{CStr, CString};
    use std::os::raw::{c_char, c_int};

    let model_c = CString::new(model_path.to_string_lossy().as_bytes())
        .map_err(|e| LocalFlowError::Asr(e.to_string()))?;
    let lang_c = lang_hint
        .filter(|s| !s.trim().is_empty())
        .and_then(|s| CString::new(s.trim()).ok());
    let prompt_c = if initial_prompt.trim().is_empty() {
        None
    } else {
        CString::new(initial_prompt.trim()).ok()
    };
    let audio = samples_16k.to_vec();
    let lang_owned = lang_hint.map(str::to_string);

    tokio::task::spawn_blocking(move || {
        let lib = android_whisper_library()?;
        let transcribe: libloading::Symbol<
            unsafe extern "C" fn(
                *const c_char,
                *const f32,
                c_int,
                *const c_char,
                *const c_char,
            ) -> *mut c_char,
        > = unsafe { lib.get(b"lf_whisper_transcribe\0") }
            .map_err(|e| LocalFlowError::Asr(format!("Missing lf_whisper_transcribe: {e}")))?;
        let free_fn: libloading::Symbol<unsafe extern "C" fn(*mut c_char)> =
            unsafe { lib.get(b"lf_whisper_free\0") }
                .map_err(|e| LocalFlowError::Asr(format!("Missing lf_whisper_free: {e}")))?;

        let raw_ptr = unsafe {
            transcribe(
                model_c.as_ptr(),
                audio.as_ptr(),
                audio.len() as c_int,
                lang_c.as_ref().map_or(std::ptr::null(), |s| s.as_ptr()),
                prompt_c.as_ref().map_or(std::ptr::null(), |s| s.as_ptr()),
            )
        };
        if raw_ptr.is_null() {
            return Err(LocalFlowError::Asr(
                "Android Whisper returned an empty buffer".to_string(),
            ));
        }
        let msg = unsafe { CStr::from_ptr(raw_ptr) }
            .to_string_lossy()
            .into_owned();
        unsafe { free_fn(raw_ptr) };

        if let Some(err) = msg.strip_prefix("ERR:") {
            return Err(LocalFlowError::Asr(err.trim().to_string()));
        }
        let trimmed = msg.trim().to_string();
        let detected = detect_text_language(&trimmed).or(lang_owned);
        Ok(TranscriptionOutput {
            text: trimmed,
            detected_language: detected,
            provider_used: "Local Whisper (Android)".to_string(),
        })
    })
    .await
    .map_err(|e| LocalFlowError::Asr(e.to_string()))?
}

#[cfg(all(not(feature = "local-whisper"), not(target_os = "android")))]
#[derive(Debug, Clone, PartialEq, Eq)]
struct WarmServerConfig {
    model_path: PathBuf,
    beam_size: u8,
    best_of: u8,
    vad_model_path: Option<PathBuf>,
    use_gpu: bool,
}

#[cfg(all(not(feature = "local-whisper"), not(target_os = "android")))]
struct WarmWhisperServer {
    config: WarmServerConfig,
    port: u16,
    child: std::process::Child,
}

#[cfg(all(not(feature = "local-whisper"), not(target_os = "android")))]
impl WarmWhisperServer {
    fn shutdown(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[cfg(all(not(feature = "local-whisper"), not(target_os = "android")))]
impl Drop for WarmWhisperServer {
    fn drop(&mut self) {
        self.shutdown();
    }
}

#[cfg(all(not(feature = "local-whisper"), not(target_os = "android")))]
static WARM_WHISPER_SERVER: tokio::sync::OnceCell<tokio::sync::Mutex<Option<WarmWhisperServer>>> =
    tokio::sync::OnceCell::const_new();

#[cfg(all(not(feature = "local-whisper"), not(target_os = "android")))]
async fn stop_warm_whisper_server_if_model(model_path: &Path) {
    if let Some(mutex) = WARM_WHISPER_SERVER.get() {
        let mut guard = mutex.lock().await;
        let matches_model = guard
            .as_ref()
            .map(|s| s.config.model_path == model_path)
            .unwrap_or(false);
        if matches_model {
            if let Some(mut srv) = guard.take() {
                srv.shutdown();
            }
        }
    }
}

#[cfg(all(not(feature = "local-whisper"), not(target_os = "android")))]
fn find_binary_on_path(name: &str) -> Option<PathBuf> {
    let path_var = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&path_var) {
        let candidate = dir.join(name);
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}

#[cfg(all(not(feature = "local-whisper"), not(target_os = "android")))]
async fn find_whisper_server_binary(models_dir: &Path) -> Option<PathBuf> {
    let bin_name = if cfg!(windows) {
        "whisper-server.exe"
    } else {
        "whisper-server"
    };
    let candidates = [
        models_dir.join("bin").join("whisper").join(bin_name),
        models_dir.join("bin").join(bin_name),
        models_dir.join(bin_name),
    ];
    for c in candidates {
        if c.is_file() {
            return Some(c);
        }
    }
    if let Some(found) = find_binary_on_path(bin_name) {
        return Some(found);
    }
    #[cfg(target_os = "windows")]
    if let Some((srv_exe, _)) = bootstrap_windows_whisper_bins(models_dir).await {
        return Some(srv_exe);
    }
    None
}

#[cfg(all(not(feature = "local-whisper"), target_os = "windows"))]
async fn bootstrap_windows_whisper_bins(models_dir: &Path) -> Option<(PathBuf, PathBuf)> {
    static LOCK: tokio::sync::OnceCell<tokio::sync::Mutex<()>> = tokio::sync::OnceCell::const_new();
    let mutex = LOCK
        .get_or_init(|| async { tokio::sync::Mutex::new(()) })
        .await;
    let _guard = mutex.lock().await;

    let bin_dir = models_dir.join("bin").join("whisper");
    let srv_path = bin_dir.join("whisper-server.exe");
    let cli_path = bin_dir.join("whisper-cli.exe");
    let valid_bin = |p: &Path| {
        std::fs::metadata(p)
            .map(|m| m.len() > 1024)
            .unwrap_or(false)
    };
    if valid_bin(&srv_path) && valid_bin(&cli_path) {
        return Some((srv_path, cli_path));
    }

    tokio::fs::create_dir_all(&bin_dir).await.ok()?;
    let client = build_http_client().ok()?;
    let url =
        "https://github.com/ggml-org/whisper.cpp/releases/download/v1.8.3/whisper-bin-x64.zip";

    for attempt in 0..3 {
        let resp = match client.get(url).send().await {
            Ok(r) if r.status().is_success() => r,
            _ => {
                tokio::time::sleep(Duration::from_millis(600 * (attempt + 1) as u64)).await;
                continue;
            }
        };
        let bytes = match tokio::time::timeout(Duration::from_secs(90), resp.bytes()).await {
            Ok(Ok(b)) if b.len() > 4096 => b,
            _ => {
                tokio::time::sleep(Duration::from_millis(600 * (attempt + 1) as u64)).await;
                continue;
            }
        };
        // Basic ZIP magic check (`PK\x03\x04` or `PK\x05\x06`).
        if !(bytes.starts_with(b"PK\x03\x04") || bytes.starts_with(b"PK\x05\x06")) {
            continue;
        }

        let bin_dir_clone = bin_dir.clone();
        let extracted = tokio::task::spawn_blocking(move || -> std::result::Result<(), String> {
            let reader = std::io::Cursor::new(bytes);
            let mut archive = zip::ZipArchive::new(reader).map_err(|e| e.to_string())?;
            let mut extracted_count = 0usize;
            for i in 0..archive.len() {
                let mut file = archive.by_index(i).map_err(|e| e.to_string())?;
                if file.is_dir() {
                    continue;
                }
                let Some(name) = file.name().rsplit(['/', '\\']).next() else {
                    continue;
                };
                if name.is_empty() || name.contains("..") {
                    continue;
                }
                if name.ends_with(".dll")
                    || name == "whisper-cli.exe"
                    || name == "whisper-server.exe"
                {
                    let dst = bin_dir_clone.join(name);
                    let tmp = bin_dir_clone.join(format!("{name}.tmp"));
                    let mut out = std::fs::File::create(&tmp).map_err(|e| e.to_string())?;
                    std::io::copy(&mut file, &mut out).map_err(|e| e.to_string())?;
                    drop(out);
                    std::fs::rename(&tmp, &dst).map_err(|e| e.to_string())?;
                    extracted_count += 1;
                }
            }
            if extracted_count == 0 {
                return Err("Zip archive did not contain whisper executables".into());
            }
            Ok(())
        })
        .await;

        if matches!(extracted, Ok(Ok(()))) && valid_bin(&srv_path) && valid_bin(&cli_path) {
            return Some((srv_path, cli_path));
        }
        tokio::time::sleep(Duration::from_millis(600 * (attempt + 1) as u64)).await;
    }

    None
}

#[cfg(all(not(feature = "local-whisper"), not(target_os = "android")))]
fn spawn_whisper_server_process(
    srv_exe: &Path,
    cfg: &WarmServerConfig,
    include_vad: bool,
) -> Option<(u16, std::process::Child)> {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").ok()?;
    let port = listener.local_addr().ok()?.port();
    drop(listener);

    let threads = optimal_cpu_threads().to_string();
    let mut cmd = std::process::Command::new(srv_exe);
    if let Some(parent) = srv_exe.parent() {
        cmd.current_dir(parent);
    }
    cmd.args([
        "-m",
        &cfg.model_path.to_string_lossy(),
        "--host",
        "127.0.0.1",
        "--port",
        &port.to_string(),
        "-t",
        &threads,
        "-bs",
        &cfg.beam_size.to_string(),
        "-bo",
        &cfg.best_of.to_string(),
        "-sns",
    ]);
    if include_vad {
        if let Some(vad_path) = cfg.vad_model_path.as_deref() {
            cmd.arg("--vad").arg("--vad-model").arg(vad_path);
        }
    }
    if !cfg.use_gpu {
        cmd.arg("--no-gpu");
    }
    cmd.stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }

    let child = cmd.spawn().ok()?;
    Some((port, child))
}

#[cfg(all(not(feature = "local-whisper"), not(target_os = "android")))]
async fn ensure_whisper_server_locked(
    guard: &mut Option<WarmWhisperServer>,
    srv_exe: &Path,
    cfg: &WarmServerConfig,
) -> Option<u16> {
    if let Some(existing) = guard.as_mut() {
        if existing.config == *cfg && matches!(existing.child.try_wait(), Ok(None)) {
            return Some(existing.port);
        }
        existing.shutdown();
        *guard = None;
    }

    let health_client = reqwest::Client::builder()
        .timeout(Duration::from_millis(250))
        .build()
        .ok()?;

    // Try with Silero VAD flags first when configured, then retry once without VAD (handles
    // older whisper-server builds or transient ephemeral port collisions).
    let attempt_vad_flags: Vec<bool> = if cfg.vad_model_path.is_some() {
        vec![true, false]
    } else {
        vec![false, false]
    };

    for include_vad in attempt_vad_flags {
        let Some((port, mut child)) = spawn_whisper_server_process(srv_exe, cfg, include_vad)
        else {
            continue;
        };
        let health_url = format!("http://127.0.0.1:{port}/");
        let mut ready = false;
        for step in 0..40 {
            if !matches!(child.try_wait(), Ok(None)) {
                break;
            }
            if let Ok(r) = health_client.get(&health_url).send().await {
                if r.status().is_success() {
                    ready = true;
                    break;
                }
            }
            let delay_ms = if step < 20 { 60 } else { 150 };
            tokio::time::sleep(Duration::from_millis(delay_ms)).await;
        }
        if ready {
            *guard = Some(WarmWhisperServer {
                config: cfg.clone(),
                port,
                child,
            });
            return Some(port);
        }
        let _ = child.kill();
        let _ = child.wait();
    }

    None
}

#[cfg(all(not(feature = "local-whisper"), not(target_os = "android")))]
async fn prewarm_whisper_server(models_dir: &Path, cfg: WarmServerConfig) -> Option<u16> {
    let srv_exe = find_whisper_server_binary(models_dir).await?;
    let mutex = WARM_WHISPER_SERVER
        .get_or_init(|| async { tokio::sync::Mutex::new(None) })
        .await;
    let mut guard = mutex.lock().await;
    ensure_whisper_server_locked(&mut guard, &srv_exe, &cfg).await
}

#[cfg(all(not(feature = "local-whisper"), not(target_os = "android")))]
async fn query_warm_whisper_server(
    port: u16,
    wav_bytes: Vec<u8>,
    lang_hint: Option<&str>,
    initial_prompt: &str,
    decode_params: DecodeParams,
) -> Option<TranscriptionOutput> {
    let url = format!("http://127.0.0.1:{port}/inference");
    let file_part = Part::bytes(wav_bytes)
        .file_name("audio.wav")
        .mime_str("audio/wav")
        .ok()?;
    let mut form = Form::new()
        .part("file", file_part)
        .text("temperature", decode_params.temperature)
        .text("response_format", "json");
    if let Some(v) = decode_params.temperature_inc {
        form = form.text("temperature_inc", v);
    }
    if let Some(v) = decode_params.no_speech_thold {
        form = form.text("no_speech_thold", v);
    }
    if let Some(v) = decode_params.entropy_thold {
        form = form.text("entropy_thold", v);
    }
    if let Some(v) = decode_params.logprob_thold {
        form = form.text("logprob_thold", v);
    }
    if let Some(lang) = lang_hint {
        form = form.text("language", lang.to_string());
    }
    if !initial_prompt.trim().is_empty() {
        form = form.text("prompt", initial_prompt.trim().to_string());
    }
    let resp = ASR_HTTP_CLIENT
        .post(&url)
        .timeout(Duration::from_secs(45))
        .multipart(form)
        .send()
        .await
        .ok()?;
    if !resp.status().is_success() {
        return None;
    }
    let json: serde_json::Value = resp.json().await.ok()?;
    let text = json["text"].as_str()?.trim().to_string();
    let detected = detect_text_language(&text).or_else(|| lang_hint.map(str::to_string));
    Some(TranscriptionOutput {
        text,
        detected_language: detected,
        provider_used: "Local Whisper (Warm Server)".to_string(),
    })
}

#[cfg(all(not(feature = "local-whisper"), not(target_os = "android")))]
async fn run_local_whisper(
    models_dir: &Path,
    model_path: &Path,
    samples_16k: &[f32],
    lang_hint: Option<&str>,
    initial_prompt: &str,
    use_gpu: bool,
    decode_params: DecodeParams,
    vad_model_path: Option<&Path>,
) -> Result<TranscriptionOutput> {
    let wav = encode_wav_16k(samples_16k)?;

    // Serialize warm-server ensure + HTTP inference under one async Mutex so concurrent calls
    // never stomp each other or fall back to cold CLI while the server is busy.
    if let Some(srv_exe) = find_whisper_server_binary(models_dir).await {
        let cfg = WarmServerConfig {
            model_path: model_path.to_path_buf(),
            beam_size: decode_params.beam_size,
            best_of: decode_params.best_of,
            vad_model_path: vad_model_path.map(Path::to_path_buf),
            use_gpu,
        };
        let mutex = WARM_WHISPER_SERVER
            .get_or_init(|| async { tokio::sync::Mutex::new(None) })
            .await;
        let mut guard = mutex.lock().await;

        for attempt in 0..2 {
            if let Some(port) = ensure_whisper_server_locked(&mut guard, &srv_exe, &cfg).await {
                if let Some(out) = query_warm_whisper_server(
                    port,
                    wav.clone(),
                    lang_hint,
                    initial_prompt,
                    decode_params,
                )
                .await
                {
                    return Ok(out);
                }
            }
            // Retry warm server once on transient failure before falling back to cold CLI
            // (preserving UTF-8 Bengali prompts via HTTP multipart on Windows).
            if attempt == 0 {
                if let Some(mut srv) = guard.take() {
                    srv.shutdown();
                }
                tokio::time::sleep(Duration::from_millis(200)).await;
            }
        }
    }

    let job_id = uuid::Uuid::new_v4();
    let tmp_wav = std::env::temp_dir().join(format!("local_flow_{job_id}.wav"));
    let out_base = std::env::temp_dir().join(format!("local_flow_{job_id}_out"));
    let out_txt = PathBuf::from(format!("{}.txt", out_base.display()));
    tokio::fs::write(&tmp_wav, &wav)
        .await
        .map_err(|e| LocalFlowError::Asr(e.to_string()))?;

    let mut cli_candidates: Vec<PathBuf> = Vec::new();
    let bin_name = if cfg!(windows) {
        "whisper-cli.exe"
    } else {
        "whisper-cli"
    };
    cli_candidates.push(models_dir.join("bin").join("whisper").join(bin_name));
    cli_candidates.push(models_dir.join("bin").join(bin_name));
    cli_candidates.push(models_dir.join(bin_name));
    #[cfg(target_os = "windows")]
    if let Some((_, cli_exe)) = bootstrap_windows_whisper_bins(models_dir).await {
        if cli_exe.exists() {
            cli_candidates.insert(0, cli_exe);
        }
    }
    cli_candidates.push(PathBuf::from(bin_name));

    let threads = optimal_cpu_threads().to_string();
    let mut args = vec![
        "-m".to_string(),
        model_path.to_string_lossy().to_string(),
        "-f".to_string(),
        tmp_wav.to_string_lossy().to_string(),
        "-t".to_string(),
        threads,
        "-bs".to_string(),
        decode_params.beam_size.to_string(),
        "-bo".to_string(),
        decode_params.best_of.to_string(),
        "-tp".to_string(),
        decode_params.temperature.to_string(),
        "-sns".to_string(),
        "-nt".to_string(),
        "-np".to_string(),
        "-otxt".to_string(),
        "-of".to_string(),
        out_base.to_string_lossy().to_string(),
    ];
    if let Some(v) = decode_params.temperature_inc {
        args.push("-tpi".to_string());
        args.push(v.to_string());
    }
    if let Some(v) = decode_params.no_speech_thold {
        args.push("-nth".to_string());
        args.push(v.to_string());
    }
    if let Some(v) = decode_params.entropy_thold {
        args.push("-et".to_string());
        args.push(v.to_string());
    }
    if let Some(v) = decode_params.logprob_thold {
        args.push("-lpt".to_string());
        args.push(v.to_string());
    }
    if let Some(vad_path) = vad_model_path {
        args.push("--vad".to_string());
        args.push("--vad-model".to_string());
        args.push(vad_path.to_string_lossy().to_string());
    }
    if let Some(l) = lang_hint {
        args.push("-l".to_string());
        args.push(l.to_string());
    }
    if !use_gpu {
        args.push("-ng".to_string());
    }
    // Windows C/C++ CLI `argv` corrupts non-ASCII UTF-8 bytes into CP1252 mojibake; pass ASCII-only on CLI fallback.
    let cli_prompt: String = if cfg!(windows) {
        initial_prompt
            .chars()
            .filter(|c| c.is_ascii())
            .collect::<String>()
            .trim()
            .to_string()
    } else {
        initial_prompt.trim().to_string()
    };
    if !cli_prompt.is_empty() {
        args.push("--prompt".to_string());
        args.push(cli_prompt);
    }

    for bin in cli_candidates {
        if bin.is_absolute() && !bin.exists() {
            continue;
        }
        let _ = tokio::fs::remove_file(&out_txt).await;
        let mut cmd = tokio::process::Command::new(&bin);
        if let Some(parent) = bin.parent() {
            if parent.is_dir() {
                cmd.current_dir(parent);
            }
        }
        cmd.args(&args);
        #[cfg(target_os = "windows")]
        {
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            cmd.creation_flags(CREATE_NO_WINDOW);
        }
        if let Ok(output) = cmd.output().await {
            if output.status.success() {
                let file_txt = tokio::fs::read_to_string(&out_txt).await.ok();
                let _ = tokio::fs::remove_file(&tmp_wav).await;
                let _ = tokio::fs::remove_file(&out_txt).await;
                let text = file_txt
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| String::from_utf8_lossy(&output.stdout).trim().to_string());
                let detected =
                    detect_text_language(&text).or_else(|| lang_hint.map(str::to_string));
                return Ok(TranscriptionOutput {
                    text,
                    detected_language: detected,
                    provider_used: "Local Whisper CLI".to_string(),
                });
            }
            let _ = tokio::fs::remove_file(&out_txt).await;
        }
    }
    let _ = tokio::fs::remove_file(&tmp_wav).await;
    let _ = tokio::fs::remove_file(&out_txt).await;
    Err(LocalFlowError::Asr(
        "Local Whisper engine could not be initialized. Check internet access once to fetch whisper-cli or configure a BYOK provider.".to_string(),
    ))
}

/// Timed transcription window for Video-to-Note / long Meeting chunked ASR.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TimedTranscriptChunk {
    pub start_ms: u64,
    pub end_ms: u64,
    pub text: String,
    pub detected_language: Option<String>,
}

fn normalize_overlap_token(tok: &str) -> String {
    tok.trim_matches(|c: char| {
        c.is_ascii_punctuation() || matches!(c, '।' | '—' | '–' | '“' | '”' | '‘' | '’' | '…' | '•')
    })
    .to_lowercase()
}

/// Remove words at the start of `next` that duplicate the trailing words of `prev_tail`
/// (from overlapping 2-second chunk windows).
pub fn strip_overlap_prefix(prev_tail: &str, next: &str) -> String {
    let prev_words: Vec<&str> = prev_tail.split_whitespace().collect();
    let next_words: Vec<&str> = next.split_whitespace().collect();
    if prev_words.is_empty() || next_words.is_empty() {
        return next.trim().to_string();
    }

    let prev_norm: Vec<String> = prev_words
        .iter()
        .map(|w| normalize_overlap_token(w))
        .collect();
    let next_norm: Vec<String> = next_words
        .iter()
        .map(|w| normalize_overlap_token(w))
        .collect();
    let max_k = prev_norm.len().min(next_norm.len()).min(20);

    for k in (1..=max_k).rev() {
        let p_slice = &prev_norm[prev_norm.len() - k..];
        let n_slice = &next_norm[..k];
        if p_slice.iter().any(|s| s.is_empty()) || n_slice.iter().any(|s| s.is_empty()) {
            continue;
        }
        if p_slice == n_slice && (k >= 2 || n_slice[0].chars().count() >= 5) {
            return next_words[k..].join(" ");
        }
    }

    next.trim().to_string()
}

/// Merge two overlapping transcript windows while deduplicating shared boundary words.
pub fn merge_overlapping_transcripts(prev: &str, next: &str) -> String {
    let p = prev.trim();
    let n = next.trim();
    if p.is_empty() {
        return n.to_string();
    }
    if n.is_empty() {
        return p.to_string();
    }
    let suffix = strip_overlap_prefix(p, n);
    if suffix.is_empty() {
        p.to_string()
    } else {
        format!("{p} {suffix}")
    }
}

/// Transcribe long audio in overlapping 25-second windows (2s overlap) with default options.
pub async fn transcribe_long_audio_chunked(
    provider: &AsrProviderConfig,
    models_dir: &Path,
    samples_16k: &[f32],
    languages: &[String],
    dictionary_terms: &[String],
) -> Result<Vec<TimedTranscriptChunk>> {
    transcribe_long_audio_chunked_with_options(
        provider,
        models_dir,
        samples_16k,
        languages,
        dictionary_terms,
        TranscribeOptions::default(),
    )
    .await
}

/// Transcribe long audio (e.g., an imported video or multi-minute recording) in 25-second windows
/// with a 2-second overlap and word-overlap deduplication.
pub async fn transcribe_long_audio_chunked_with_options(
    provider: &AsrProviderConfig,
    models_dir: &Path,
    samples_16k: &[f32],
    languages: &[String],
    dictionary_terms: &[String],
    options: TranscribeOptions,
) -> Result<Vec<TimedTranscriptChunk>> {
    if samples_16k.is_empty() {
        return Ok(Vec::new());
    }

    let chunk_samples = 16_000 * LONG_AUDIO_CHUNK_SECS; // 25s
    let overlap_samples = 16_000 * LONG_AUDIO_OVERLAP_SECS; // 2s
    let stride = chunk_samples - overlap_samples; // 23s

    let mut chunks: Vec<TimedTranscriptChunk> = Vec::new();
    let mut prev_tail = String::new();
    let mut attempted_chunks = 0usize;
    let mut failed_chunks = 0usize;
    let mut last_err: Option<LocalFlowError> = None;

    let mut start = 0usize;
    let mut idx = 0usize;
    while start < samples_16k.len() {
        let end = (start + chunk_samples).min(samples_16k.len());
        let is_last = end == samples_16k.len();
        let slice = &samples_16k[start..end];

        // Skip purely silent windows.
        let rms = (slice.iter().map(|s| s * s).sum::<f32>() / slice.len().max(1) as f32).sqrt();
        if rms >= 0.0015 {
            attempted_chunks += 1;
            let start_ms = (start as u64 * 1000) / 16_000;
            let end_ms = (end as u64 * 1000) / 16_000;
            match transcribe_audio_with_options(
                provider,
                models_dir,
                slice,
                languages,
                dictionary_terms,
                options,
            )
            .await
            {
                Ok(out) => {
                    let raw_txt = out.text.trim();
                    let deduped = if !prev_tail.is_empty() {
                        strip_overlap_prefix(&prev_tail, raw_txt)
                    } else {
                        raw_txt.to_string()
                    };
                    if !deduped.is_empty() {
                        let sub_segs = split_chunk_into_sentences(&deduped, start_ms, end_ms);
                        for (sub_start, sub_end, sub_text) in sub_segs {
                            chunks.push(TimedTranscriptChunk {
                                start_ms: sub_start,
                                end_ms: sub_end,
                                text: sub_text,
                                detected_language: out.detected_language.clone(),
                            });
                        }
                        prev_tail = raw_txt.to_string();
                    }
                }
                Err(e) => {
                    failed_chunks += 1;
                    tracing::warn!("chunk {idx} transcription failed: {e}");
                    if is_last && chunks.is_empty() {
                        return Err(e);
                    }
                    last_err = Some(e);
                }
            }
        }

        if is_last {
            break;
        }
        start += stride;
        idx += 1;
    }

    if failed_chunks > 0 {
        if failed_chunks * 2 > attempted_chunks.max(1) {
            return Err(last_err.unwrap_or_else(|| {
                LocalFlowError::Asr(format!(
                    "{failed_chunks}/{attempted_chunks} audio chunks failed to transcribe"
                ))
            }));
        }
        tracing::warn!(
            "Long-audio transcription finished with partial failures ({failed_chunks}/{attempted_chunks} chunks failed)"
        );
    }

    Ok(chunks)
}

/// Breaks long ASR windows on English & Bengali sentence punctuation so Video & Meeting
/// transcripts show clean, readable timestamped captions instead of long text walls.
fn split_chunk_into_sentences(text: &str, start_ms: u64, end_ms: u64) -> Vec<(u64, u64, String)> {
    let mut sentences: Vec<String> = Vec::new();
    let mut cur = String::new();
    for ch in text.chars() {
        cur.push(ch);
        if matches!(ch, '.' | '!' | '?' | '।' | '\n') && cur.split_whitespace().count() >= 5 {
            let trimmed = cur.trim().to_string();
            if !trimmed.is_empty() {
                sentences.push(trimmed);
            }
            cur.clear();
        }
    }
    if !cur.trim().is_empty() {
        sentences.push(cur.trim().to_string());
    }
    if sentences.is_empty() {
        return Vec::new();
    }
    let sentence_count = sentences.len();
    let total_chars: usize = sentences.iter().map(|s| s.chars().count().max(1)).sum();
    let span = end_ms.saturating_sub(start_ms).max(1);
    let mut cursor = start_ms;
    let mut out = Vec::with_capacity(sentence_count);
    for (idx, s) in sentences.into_iter().enumerate() {
        let len = s.chars().count().max(1);
        let seg_end = if idx + 1 == sentence_count {
            end_ms
        } else {
            let portion = ((span as f64) * (len as f64 / total_chars.max(1) as f64)) as u64;
            (cursor + portion.max(1_000)).min(end_ms)
        };
        out.push((cursor, seg_end, s));
        cursor = seg_end;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decoding_profile_parsing_and_bangla_auto_upgrade() {
        assert_eq!(
            DecodingProfile::from_str_lossy("fast"),
            DecodingProfile::Fast
        );
        assert_eq!(
            DecodingProfile::from_str_lossy("accurate-bangla"),
            DecodingProfile::AccurateBangla
        );
        assert_eq!(
            DecodingProfile::from_str_lossy("unknown"),
            DecodingProfile::Balanced
        );

        let (eff, params) = resolve_decode_params(
            DecodingProfile::Balanced,
            "bangla-whisper-medium-q6_k",
            &["auto".into()],
        );
        assert_eq!(eff, DecodingProfile::Balanced);
        assert_eq!(params.beam_size, 1);
        assert_eq!(params.best_of, 1);

        let (eff_acc, params_acc) = resolve_decode_params(
            DecodingProfile::AccurateBangla,
            "bangla-whisper-medium-q6_k",
            &["bn".into()],
        );
        assert_eq!(eff_acc, DecodingProfile::AccurateBangla);
        assert_eq!(params_acc.beam_size, 5);
        assert_eq!(params_acc.best_of, 5);

        let (eff_en, params_en) = resolve_decode_params(
            DecodingProfile::Balanced,
            "whisper-base-q5_1",
            &["en".into()],
        );
        assert_eq!(eff_en, DecodingProfile::Balanced);
        assert_eq!(params_en.beam_size, 1);
    }

    #[test]
    fn prompt_respects_token_budget_and_avoids_english_bias() {
        // Pure English with auto + non-Bangla model must NOT inject Bengali anchor.
        let en_auto = build_initial_prompt_for_context(
            &["LocalFlow".into()],
            &["auto".into()],
            Some("whisper-base-q5_1"),
        );
        assert!(!en_auto.contains("বাংলা"));
        assert!(en_auto.contains("LocalFlow"));

        // Auto paired with Bangla model or explicit `bn` DOES inject Bengali anchor.
        let bn_auto = build_initial_prompt_for_context(
            &["LocalFlow".into()],
            &["auto".into()],
            Some("bangla-whisper-medium-q6_k"),
        );
        assert!(bn_auto.contains("বাংলা"));

        // 250 terms must stay safely inside MAX_PROMPT_TOKEN_BUDGET.
        let terms: Vec<String> = (0..250).map(|i| format!("term{i}")).collect();
        let prompt = build_initial_prompt(&terms);
        assert!(prompt.contains("term0"));
        assert!(!prompt.contains("term249"));
        assert!(
            estimate_whisper_tokens(&prompt) <= MAX_PROMPT_TOKEN_BUDGET,
            "prompt exceeded token budget: {}",
            estimate_whisper_tokens(&prompt)
        );
    }

    #[test]
    fn bilingual_prompt_and_script_ratio_detection_work() {
        let prompt =
            build_initial_prompt_for_languages(&["LocalFlow".into()], &["en".into(), "bn".into()]);
        assert!(prompt.contains("বাংলা"));
        assert!(prompt.contains("LocalFlow"));
        assert_eq!(
            detect_text_language("আজকের মিটিং খুব ভালো হয়েছে।").as_deref(),
            Some("bn")
        );
        // English prose merely mentioning one short Bengali word (< 8% Bengali ratio) uses whatlang.
        let mostly_en = "We are building a fast cross-platform Rust dictation engine with great support for বাংলা typography.";
        assert!(bengali_script_ratio(mostly_en) < 0.08);
        assert_eq!(detect_text_language(mostly_en).as_deref(), Some("eng"));
    }

    #[test]
    fn catalog_includes_verified_bengali_models_and_threads_bounded() {
        let cat = builtin_model_catalog(&std::env::temp_dir());
        let small = cat
            .iter()
            .find(|m| m.id == "bangla-whisper-small-q5")
            .unwrap();
        assert_eq!(small.size_mb, 175);
        let med_q5 = cat
            .iter()
            .find(|m| m.id == "bangla-whisper-medium-q5")
            .unwrap();
        assert_eq!(med_q5.size_mb, 539);
        let med_q6 = cat
            .iter()
            .find(|m| m.id == "bangla-whisper-medium-q6_k")
            .unwrap();
        assert_eq!(med_q6.size_mb, 610);
        assert!(med_q6.recommended);
        assert_eq!(med_q6.filename, "ggml-bangla-medium-q6_k.bin");
        let med_q8 = cat
            .iter()
            .find(|m| m.id == "bangla-whisper-medium-q8_0")
            .unwrap();
        assert_eq!(med_q8.size_mb, 786);
        assert!(!cat.iter().any(|m| m.id.contains("ehzawad")));

        // Tiny corrupt file must NOT be treated as installed.
        let dir = std::env::temp_dir().join(format!("lf_tiny_model_{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("ggml-bangla-medium-q6_k.bin"), b"corrupt").unwrap();
        let cat_check = builtin_model_catalog(&dir);
        assert!(
            !cat_check
                .iter()
                .find(|m| m.id == "bangla-whisper-medium-q6_k")
                .unwrap()
                .installed
        );
        assert!(resolve_model_path(&dir, "bangla-whisper-medium-q6_k").is_none());
        let _ = std::fs::remove_dir_all(&dir);

        let threads = optimal_cpu_threads();
        assert!((1..=10).contains(&threads));
    }

    #[test]
    fn overlap_merge_and_deepgram_url_encoding_work() {
        assert_eq!(
            merge_overlapping_transcripts(
                "আজকের মিটিংয়ে আমরা প্রজেক্ট রোডম্যাপ নিয়ে",
                "প্রজেক্ট রোডম্যাপ নিয়ে আলোচনা করলাম।"
            ),
            "আজকের মিটিংয়ে আমরা প্রজেক্ট রোডম্যাপ নিয়ে আলোচনা করলাম।"
        );
        assert_eq!(
            merge_overlapping_transcripts(
                "We should finalize the release notes,",
                "finalize the release notes before Friday."
            ),
            "We should finalize the release notes, before Friday."
        );
        assert_eq!(
            strip_overlap_prefix("Hello world from Dhaka", "from Dhaka"),
            ""
        );

        let url = build_deepgram_url("nova-3", Some("bn"), &["LocalFlow".into(), "বাংলা AI".into()]);
        assert!(url.contains("model=nova-3"));
        assert!(url.contains("language=bn"));
        assert!(url.contains("keyterm=LocalFlow"));
        assert!(url.contains("keyterm=%E0%A6%AC%E0%A6%BE%E0%A6%82%E0%A6%B2%E0%A6%BE%20AI"));
        assert!(!url.contains(' '));
    }

    #[test]
    fn split_chunk_sentences_handles_bengali_dari_and_english() {
        let text = "আজকের ভিডিওতে আমরা রাস্ট প্রজেক্ট দেখব। This architecture runs offline on Windows and Android.";
        let segs = split_chunk_into_sentences(text, 0, 40_000);
        assert_eq!(segs.len(), 2);
        assert!(segs[0].2.contains("রাস্ট"));
        assert!(segs[1].2.contains("Android"));
        assert_eq!(segs[0].0, 0);
        assert_eq!(segs[1].1, 40_000);
    }

    #[tokio::test]
    async fn streaming_sha256_and_silent_transcribe_work() {
        let dir = std::env::temp_dir().join(format!("lf_sha_{}", uuid::Uuid::new_v4()));
        tokio::fs::create_dir_all(&dir).await.unwrap();
        let file = dir.join("payload.bin");
        let payload = vec![b'a'; 2 * 1024 * 1024 + 13];
        let expected = hex::encode(Sha256::digest(&payload));
        tokio::fs::write(&file, &payload).await.unwrap();
        assert!(verify_file_sha256_streaming(&file, &expected)
            .await
            .unwrap());
        assert!(!verify_file_sha256_streaming(&file, "deadbeef")
            .await
            .unwrap());
        let _ = tokio::fs::remove_dir_all(&dir).await;

        // Pure silence skips ASR immediately and returns empty output.
        let out = transcribe_audio(
            &AsrProviderConfig::LocalWhisper {
                model_id: "nonexistent".into(),
                use_gpu: false,
            },
            &dir,
            &vec![0.0_f32; 48_000],
            &["bn".into()],
            &[],
        )
        .await
        .unwrap();
        assert!(out.text.is_empty());
        assert_eq!(out.provider_used, "empty");
    }

    #[tokio::test]
    async fn recovers_from_416_stale_partial_file() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();

        let server = tokio::spawn(async move {
            for idx in 0..2 {
                let (mut sock, _) = listener.accept().await.unwrap();
                let mut buf = [0u8; 2048];
                let n = sock.read(&mut buf).await.unwrap();
                let req = String::from_utf8_lossy(&buf[..n]).to_ascii_lowercase();
                if idx == 0 {
                    assert!(req.contains("range: bytes=999-"), "got: {req}");
                    sock.write_all(
                        b"HTTP/1.1 416 Range Not Satisfiable\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                    )
                    .await
                    .unwrap();
                } else {
                    assert!(!req.contains("range:"), "unexpected range on retry: {req}");
                    let body = vec![b'x'; 2048];
                    let hdr = format!(
                        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        body.len()
                    );
                    sock.write_all(hdr.as_bytes()).await.unwrap();
                    sock.write_all(&body).await.unwrap();
                }
            }
        });

        let dir = std::env::temp_dir().join(format!("lf_test_416_{}", uuid::Uuid::new_v4()));
        tokio::fs::create_dir_all(&dir).await.unwrap();
        let part = dir.join("test_416.bin.part");
        let final_path = dir.join("test_416.bin");
        tokio::fs::write(&part, vec![b'z'; 999]).await.unwrap();

        let urls = vec![format!("http://{addr}/test_416.bin")];
        download_urls_resumable(
            "Test 416 Recovery",
            "test_416.bin",
            &urls,
            &final_path,
            &part,
            2048,
            None,
            Arc::new(AtomicBool::new(false)),
            |_, _| {},
        )
        .await
        .unwrap();

        assert_eq!(tokio::fs::metadata(&final_path).await.unwrap().len(), 2048);
        assert!(!part.exists());

        server.await.unwrap();
        let _ = tokio::fs::remove_dir_all(&dir).await;
    }
}
