use local_flow_audio::{encode_wav_16k, normalize_whisper_agc, trim_silence_16k};
use local_flow_core::{AsrProviderConfig, LocalFlowError, ModelCatalogEntry, ModelKind, Result};
use reqwest::multipart::{Form, Part};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tokio::io::AsyncWriteExt;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TranscriptionOutput {
    pub text: String,
    pub detected_language: Option<String>,
    pub provider_used: String,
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
            size_mb: 167,
            description: "Fine-tuned specifically for natural বাংলা + English loanword speech on laptops & phones (~167 MB).".into(),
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
            size_mb: 514,
            description: "Industry-leading fine-tuned বাংলা Whisper Medium for crisp Bengali speech, accents & lectures (~514 MB).".into(),
            download_url: "https://huggingface.co/tastudioby0mf99/tas-bangla-whisper/resolve/main/ggml-bangla-medium-q5.bin".into(),
            sha256: None,
            filename: "ggml-bangla-medium-q5.bin".into(),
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
            e.installed = models_dir.join(&e.filename).exists();
            e.partial_bytes = if e.installed {
                std::fs::metadata(models_dir.join(&e.filename))
                    .map(|m| m.len())
                    .unwrap_or(0)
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
    if primary.contains("cdn-lfs") {
        urls.push(primary.to_string());
    }
    urls.dedup();
    urls
}

fn parse_content_range_total(value: &str) -> Option<u64> {
    value.rsplit('/').next()?.trim().parse::<u64>().ok()
}

/// Download (or resume) one catalog model.
///
/// * resumes from an existing `*.part` file with an HTTP `Range` request,
/// * retries with backoff and falls back to mirrors,
/// * reports `(downloaded_bytes, total_bytes)` throttled progress,
/// * honours a cancellation token between every chunk,
/// * verifies size / optional sha256 before the atomic rename.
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

    // Already complete? Then there is nothing to do.
    if final_path.exists() {
        let size = tokio::fs::metadata(&final_path)
            .await
            .map(|m| m.len())
            .unwrap_or(0);
        if size > 0 {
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

    for attempt in 0..DOWNLOAD_ATTEMPTS {
        for url in urls {
            if cancel.load(Ordering::SeqCst) {
                return Err(LocalFlowError::Asr("Download cancelled".into()));
            }

            let mut existing = tokio::fs::metadata(part_path)
                .await
                .map(|m| m.len())
                .unwrap_or(0);

            let mut request = client.get(url);
            if existing > 0 {
                request = request.header(reqwest::header::RANGE, format!("bytes={existing}-"));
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
                let _ = tokio::fs::remove_file(&part_path).await;
                last_error = format!("{url}: HTTP 416 (reset partial cache)");
                continue;
            }

            let resuming = resp.status() == reqwest::StatusCode::PARTIAL_CONTENT;
            if !(resp.status().is_success() || resuming) {
                last_error = format!("{url}: HTTP {}", resp.status());
                continue;
            }
            if !resuming {
                existing = 0;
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
                        break;
                    }
                    Err(_) => {
                        last_error = format!(
                            "{url}: socket stalled for {}s — resuming",
                            CHUNK_READ_TIMEOUT.as_secs()
                        );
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
                    let _ = tokio::fs::remove_file(&part_path).await;
                    last_error = format!("{url}: oversize partial ({have} > {total}) — reset");
                    continue;
                }
                Some(total) if total > 0 => have >= total,
                _ => stream_eof && have > 0 && have >= (estimated_total / 2).max(1024),
            };

            if !complete {
                if last_error == "could not start the transfer" {
                    last_error = format!(
                        "{url}: incomplete transfer ({have} of {display_total} bytes) — will resume"
                    );
                }
                continue;
            }

            if let Some(expected) = expected_sha256 {
                let bytes = tokio::fs::read(part_path).await.map_err(storage_err)?;
                let digest = hex::encode(Sha256::digest(&bytes));
                if !digest.eq_ignore_ascii_case(expected) {
                    let _ = tokio::fs::remove_file(part_path).await;
                    last_error = format!("{filename}: checksum mismatch");
                    continue;
                }
            }

            on_progress(have, have);
            tokio::fs::rename(part_path, final_path)
                .await
                .map_err(storage_err)?;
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

/// Delete a downloaded model (and any partial file) so it can be re-fetched.
pub async fn delete_model(models_dir: &Path, model_id: &str) -> Result<()> {
    let entry = builtin_model_catalog(models_dir)
        .into_iter()
        .find(|m| m.id == model_id)
        .ok_or_else(|| LocalFlowError::Asr(format!("Unknown model id: {model_id}")))?;
    for path in [
        models_dir.join(&entry.filename),
        models_dir.join(format!("{}.part", entry.filename)),
    ] {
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
        .clamp(4, 10)
}

/// Pre-warm the configured local Whisper model in background RAM so first dictation has low latency.
pub async fn prewarm_local_asr(models_dir: &Path, model_id: &str) {
    #[cfg(all(not(feature = "local-whisper"), target_os = "windows"))]
    {
        if let Some(model_path) = resolve_model_path(models_dir, model_id) {
            let _ = ensure_whisper_server_warm(models_dir, &model_path).await;
        }
    }
    #[cfg(not(all(not(feature = "local-whisper"), target_os = "windows")))]
    let _ = (models_dir, model_id);
}

/// Transcribe 16 kHz mono f32 audio using the configured ASR engine.
pub async fn transcribe_audio(
    provider: &AsrProviderConfig,
    models_dir: &Path,
    samples_16k: &[f32],
    selected_languages: &[String],
    dictionary_terms: &[String],
) -> Result<TranscriptionOutput> {
    if samples_16k.len() < 1600 {
        return Ok(TranscriptionOutput {
            text: String::new(),
            detected_language: selected_languages.first().cloned(),
            provider_used: "empty".to_string(),
        });
    }

    let trimmed_samples = trim_silence_16k(samples_16k);
    let agc_samples = normalize_whisper_agc(&trimmed_samples);
    let initial_prompt = build_initial_prompt_for_languages(dictionary_terms, selected_languages);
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
            run_local_whisper(
                &model_path,
                &agc_samples,
                local_whisper_lang,
                &initial_prompt,
                *use_gpu,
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

            let client = reqwest::Client::new();
            let resp = client
                .post(&url)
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
            let mut url = format!(
                "https://api.deepgram.com/v1/listen?model={model}&smart_format=true"
            );
            if let Some(lang) = cloud_lang_hint {
                url.push_str(&format!("&language={lang}"));
            } else {
                url.push_str("&detect_language=true");
            }
            let client = reqwest::Client::new();
            let resp = client
                .post(&url)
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
            let detected = detect_text_language(&text);
            Ok(TranscriptionOutput {
                text,
                detected_language: detected,
                provider_used: "Deepgram".to_string(),
            })
        }
    }
}

fn redact_asr_secret(msg: &str, secret: &str) -> String {
    let trimmed = secret.trim();
    if trimmed.is_empty() {
        return msg.to_string();
    }
    msg.replace(trimmed, "[REDACTED]")
}

pub fn build_initial_prompt(dictionary_terms: &[String]) -> String {
    build_initial_prompt_for_languages(dictionary_terms, &[])
}

/// Builds Whisper's conditioning prompt, anchoring native Bengali Unicode script & mixed
/// Bengali-English ("Banglish") phrasing whenever Bengali (`bn`) or `auto` is enabled.
pub fn build_initial_prompt_for_languages(
    dictionary_terms: &[String],
    selected_languages: &[String],
) -> String {
    let has_bn = selected_languages.iter().any(|l| {
        matches!(
            l.trim().to_ascii_lowercase().as_str(),
            "bn" | "ben" | "auto"
        )
    });
    let mut parts: Vec<String> = Vec::new();
    if has_bn {
        parts.push(
            "বাংলা এবং English মিশ্র কথোপকথন। হ্যালো, ঠিক আছে, প্রজেক্ট, মিটিং, অডিও, ভিডিও সামারি।"
                .to_string(),
        );
    }
    let terms: Vec<&str> = dictionary_terms
        .iter()
        .map(String::as_str)
        .filter(|s| !s.is_empty())
        .take(200)
        .collect();
    if !terms.is_empty() {
        parts.push(format!("Custom vocabulary: {}.", terms.join(", ")));
    }
    parts.join(" ")
}

pub fn detect_text_language(text: &str) -> Option<String> {
    if text.chars().any(|c| ('\u{0980}'..='\u{09FF}').contains(&c)) {
        return Some("bn".to_string());
    }
    whatlang::detect(text).map(|info| info.lang().code().to_string())
}

#[cfg(feature = "local-whisper")]
async fn run_local_whisper(
    model_path: &Path,
    samples_16k: &[f32],
    lang_hint: Option<&str>,
    initial_prompt: &str,
    use_gpu: bool,
) -> Result<TranscriptionOutput> {
    let path = model_path.to_path_buf();
    let audio = samples_16k.to_vec();
    let lang = lang_hint.map(str::to_string);
    let prompt = initial_prompt.to_string();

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
        let mut params =
            whisper_rs::FullParams::new(whisper_rs::SamplingStrategy::Greedy { best_of: 1 });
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
async fn run_local_whisper(
    model_path: &Path,
    samples_16k: &[f32],
    lang_hint: Option<&str>,
    initial_prompt: &str,
    _use_gpu: bool,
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
        let lib = unsafe { libloading::Library::new("libwhisper_lf.so") }.map_err(|e| {
            LocalFlowError::Asr(format!("Native Android Whisper engine not loaded: {e}"))
        })?;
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

#[cfg(all(not(feature = "local-whisper"), target_os = "windows"))]
struct WarmWhisperServer {
    model_path: PathBuf,
    port: u16,
    child: std::process::Child,
}

#[cfg(all(not(feature = "local-whisper"), target_os = "windows"))]
impl Drop for WarmWhisperServer {
    fn drop(&mut self) {
        let _ = self.child.kill();
    }
}

#[cfg(all(not(feature = "local-whisper"), target_os = "windows"))]
static WARM_WHISPER_SERVER: tokio::sync::OnceCell<tokio::sync::Mutex<Option<WarmWhisperServer>>> =
    tokio::sync::OnceCell::const_new();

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
    if srv_path.exists() && cli_path.exists() {
        return Some((srv_path, cli_path));
    }

    tokio::fs::create_dir_all(&bin_dir).await.ok()?;
    let client = build_http_client().ok()?;
    let url =
        "https://github.com/ggml-org/whisper.cpp/releases/download/v1.8.3/whisper-bin-x64.zip";
    let resp = client.get(url).send().await.ok()?;
    if !resp.status().is_success() {
        return None;
    }
    let bytes = tokio::time::timeout(Duration::from_secs(90), resp.bytes())
        .await
        .ok()?
        .ok()?;
    let bin_dir_clone = bin_dir.clone();
    let ok = tokio::task::spawn_blocking(move || -> std::result::Result<(), String> {
        let reader = std::io::Cursor::new(bytes);
        let mut archive = zip::ZipArchive::new(reader).map_err(|e| e.to_string())?;
        for i in 0..archive.len() {
            let mut file = archive.by_index(i).map_err(|e| e.to_string())?;
            if file.is_dir() {
                continue;
            }
            let Some(name) = file.name().rsplit('/').next() else {
                continue;
            };
            if name.ends_with(".dll") || name == "whisper-cli.exe" || name == "whisper-server.exe" {
                let dst = bin_dir_clone.join(name);
                let mut out = std::fs::File::create(&dst).map_err(|e| e.to_string())?;
                std::io::copy(&mut file, &mut out).map_err(|e| e.to_string())?;
            }
        }
        Ok(())
    })
    .await
    .ok()?
    .is_ok();

    if ok && srv_path.exists() {
        Some((srv_path, cli_path))
    } else {
        None
    }
}

#[cfg(all(not(feature = "local-whisper"), target_os = "windows"))]
async fn ensure_whisper_server_warm(models_dir: &Path, model_path: &Path) -> Option<u16> {
    let (srv_exe, _) = bootstrap_windows_whisper_bins(models_dir).await?;
    if !srv_exe.exists() {
        return None;
    }

    let mutex = WARM_WHISPER_SERVER
        .get_or_init(|| async { tokio::sync::Mutex::new(None) })
        .await;
    let mut guard = mutex.lock().await;

    if let Some(existing) = guard.as_mut() {
        if existing.model_path == model_path && matches!(existing.child.try_wait(), Ok(None)) {
            return Some(existing.port);
        }
        let _ = existing.child.kill();
        *guard = None;
    }

    let listener = std::net::TcpListener::bind("127.0.0.1:0").ok()?;
    let port = listener.local_addr().ok()?.port();
    drop(listener);

    let threads = optimal_cpu_threads().to_string();
    let mut cmd = std::process::Command::new(&srv_exe);
    if let Some(parent) = srv_exe.parent() {
        cmd.current_dir(parent);
    }
    cmd.args([
        "-m",
        &model_path.to_string_lossy(),
        "--host",
        "127.0.0.1",
        "--port",
        &port.to_string(),
        "-t",
        &threads,
        "-bs",
        "1",
        "-bo",
        "1",
        "-sns",
    ])
    .stdout(std::process::Stdio::null())
    .stderr(std::process::Stdio::null());
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }

    let mut child = cmd.spawn().ok()?;
    let health_client = reqwest::Client::builder()
        .timeout(Duration::from_millis(450))
        .build()
        .ok()?;
    let health_url = format!("http://127.0.0.1:{port}/");
    let mut ready = false;
    for _ in 0..32 {
        if !matches!(child.try_wait(), Ok(None)) {
            break;
        }
        if let Ok(r) = health_client.get(&health_url).send().await {
            if r.status().is_success() {
                ready = true;
                break;
            }
        }
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
    if !ready {
        let _ = child.kill();
        return None;
    }

    *guard = Some(WarmWhisperServer {
        model_path: model_path.to_path_buf(),
        port,
        child,
    });
    Some(port)
}

#[cfg(all(not(feature = "local-whisper"), target_os = "windows"))]
async fn query_warm_whisper_server(
    port: u16,
    wav_bytes: Vec<u8>,
    lang_hint: Option<&str>,
    initial_prompt: &str,
) -> Option<TranscriptionOutput> {
    let url = format!("http://127.0.0.1:{port}/inference");
    let file_part = Part::bytes(wav_bytes)
        .file_name("audio.wav")
        .mime_str("audio/wav")
        .ok()?;
    let mut form = Form::new()
        .part("file", file_part)
        .text("temperature", "0.0")
        .text("response_format", "json");
    if let Some(lang) = lang_hint {
        form = form.text("language", lang.to_string());
    }
    if !initial_prompt.trim().is_empty() {
        form = form.text("prompt", initial_prompt.trim().to_string());
    }
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(35))
        .build()
        .ok()?;
    let resp = client.post(&url).multipart(form).send().await.ok()?;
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
    model_path: &Path,
    samples_16k: &[f32],
    lang_hint: Option<&str>,
    initial_prompt: &str,
    _use_gpu: bool,
) -> Result<TranscriptionOutput> {
    let wav = encode_wav_16k(samples_16k)?;

    #[cfg(target_os = "windows")]
    if let Some(models_dir) = model_path.parent() {
        if let Some(port) = ensure_whisper_server_warm(models_dir, model_path).await {
            if let Some(out) =
                query_warm_whisper_server(port, wav.clone(), lang_hint, initial_prompt).await
            {
                return Ok(out);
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
    if let Some(parent) = model_path.parent() {
        let bin_name = if cfg!(windows) {
            "whisper-cli.exe"
        } else {
            "whisper-cli"
        };
        cli_candidates.push(parent.join("bin").join("whisper").join(bin_name));
        cli_candidates.push(parent.join("bin").join(bin_name));
        cli_candidates.push(parent.join(bin_name));
        #[cfg(target_os = "windows")]
        if let Some((_, cli_exe)) = bootstrap_windows_whisper_bins(parent).await {
            if cli_exe.exists() {
                cli_candidates.insert(0, cli_exe);
            }
        }
    }
    cli_candidates.push(PathBuf::from(if cfg!(windows) {
        "whisper-cli.exe"
    } else {
        "whisper-cli"
    }));

    let threads = optimal_cpu_threads().to_string();
    let mut args = vec![
        "-m".to_string(),
        model_path.to_string_lossy().to_string(),
        "-f".to_string(),
        tmp_wav.to_string_lossy().to_string(),
        "-t".to_string(),
        threads,
        "-bs".to_string(),
        "1".to_string(),
        "-bo".to_string(),
        "1".to_string(),
        "-sns".to_string(),
        "-nt".to_string(),
        "-np".to_string(),
        "-otxt".to_string(),
        "-of".to_string(),
        out_base.to_string_lossy().to_string(),
    ];
    if let Some(l) = lang_hint {
        args.push("-l".to_string());
        args.push(l.to_string());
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
            let file_txt = tokio::fs::read_to_string(&out_txt).await.ok();
            let _ = tokio::fs::remove_file(&tmp_wav).await;
            let _ = tokio::fs::remove_file(&out_txt).await;
            if output.status.success() {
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

/// Transcribe long audio (e.g., an imported video or multi-minute recording) in 45-second windows,
/// yielding timestamped chunks suitable for Video-to-Note Transcript & AI Summarization.
pub async fn transcribe_long_audio_chunked(
    provider: &AsrProviderConfig,
    models_dir: &Path,
    samples_16k: &[f32],
    languages: &[String],
    dictionary_terms: &[String],
) -> Result<Vec<TimedTranscriptChunk>> {
    if samples_16k.is_empty() {
        return Ok(Vec::new());
    }

    let chunk_samples = 16_000 * 45; // 45s windows keep Whisper fast & prevent OOM/timeouts
    let mut chunks = Vec::new();
    let total_chunks = samples_16k.len().div_ceil(chunk_samples);

    for idx in 0..total_chunks {
        let start = idx * chunk_samples;
        let end = ((idx + 1) * chunk_samples).min(samples_16k.len());
        let slice = &samples_16k[start..end];
        // Skip purely silent chunks
        let rms = (slice.iter().map(|s| s * s).sum::<f32>() / slice.len().max(1) as f32).sqrt();
        if rms < 0.0015 {
            continue;
        }
        let start_ms = (start as u64 * 1000) / 16_000;
        let end_ms = (end as u64 * 1000) / 16_000;
        match transcribe_audio(provider, models_dir, slice, languages, dictionary_terms).await {
            Ok(out) => {
                let txt = out.text.trim().to_string();
                if !txt.is_empty() {
                    let sub_segs = split_chunk_into_sentences(&txt, start_ms, end_ms);
                    for (sub_start, sub_end, sub_text) in sub_segs {
                        chunks.push(TimedTranscriptChunk {
                            start_ms: sub_start,
                            end_ms: sub_end,
                            text: sub_text,
                            detected_language: out.detected_language.clone(),
                        });
                    }
                }
            }
            Err(e) => {
                if chunks.is_empty() && idx == total_chunks - 1 {
                    return Err(e);
                }
                tracing::warn!("chunk {idx} transcription skipped: {e}");
            }
        }
    }

    Ok(chunks)
}

/// Breaks long ASR windows on English & Bengali sentence punctuation so Video & Meeting
/// transcripts show clean, readable timestamped captions instead of 45-second text walls.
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
    let total_chars: usize = sentences.iter().map(|s| s.chars().count().max(1)).sum();
    let span = end_ms.saturating_sub(start_ms).max(1);
    let mut cursor = start_ms;
    let mut out = Vec::with_capacity(sentences.len());
    for (idx, s) in sentences.into_iter().enumerate() {
        let len = s.chars().count().max(1);
        let seg_end = if idx + 1 == out.capacity() {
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
    fn builds_prompt_up_to_200_terms() {
        let terms: Vec<String> = (0..250).map(|i| format!("term{i}")).collect();
        let prompt = build_initial_prompt(&terms);
        assert!(prompt.contains("term0"));
        assert!(prompt.contains("term199"));
        assert!(!prompt.contains("term200"));
    }

    #[test]
    fn bilingual_prompt_and_bengali_detection_work() {
        let prompt =
            build_initial_prompt_for_languages(&["LocalFlow".into()], &["en".into(), "bn".into()]);
        assert!(prompt.contains("বাংলা"));
        assert!(prompt.contains("LocalFlow"));
        assert_eq!(
            detect_text_language("আজকের মিটিং খুব ভালো হয়েছে।").as_deref(),
            Some("bn")
        );
    }

    #[test]
    fn bilingual_models_present_in_catalog_and_threads_bounded() {
        let cat = builtin_model_catalog(&std::env::temp_dir());
        for id in [
            "bangla-whisper-small-q5",
            "bangla-whisper-medium-q5",
            "whisper-medium-q5_0",
            "qwen3-1.7b-instruct-q4",
            "gemma-3-4b-it-q4",
            "multilingual-e5-small-q8",
        ] {
            assert!(cat.iter().any(|m| m.id == id), "missing catalog id {id}");
        }
        let threads = optimal_cpu_threads();
        assert!((2..=10).contains(&threads));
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
