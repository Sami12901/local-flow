use local_flow_audio::{encode_wav_16k, normalize_whisper_agc};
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
            name: "Whisper Small (Quantized)".into(),
            kind: ModelKind::AsrWhisper,
            size_mb: 190,
            description: "High multilingual accuracy across 99+ languages with modest RAM usage.".into(),
            download_url: "https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-small-q5_1.bin".into(),
            sha256: None,
            filename: "ggml-small-q5_1.bin".into(),
            installed: false,
            partial_bytes: 0,
            recommended: false,
        },
        ModelCatalogEntry {
            id: "whisper-large-v3-turbo-q5_0".into(),
            name: "Whisper Large v3 Turbo (Q5)".into(),
            kind: ModelKind::AsrWhisper,
            size_mb: 574,
            description: "Near-cloud accuracy for tough technical terms, accents, and meetings.".into(),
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
            id: "qwen2.5-1.5b-instruct-q4".into(),
            name: "Qwen 2.5 1.5B Instruct (GGUF)".into(),
            kind: ModelKind::LlmGguf,
            size_mb: 986,
            description: "Optional local AI model for Command Mode, Polish Transforms, and Meeting Summaries.".into(),
            download_url: "https://huggingface.co/Qwen/Qwen2.5-1.5B-Instruct-GGUF/resolve/main/qwen2.5-1.5b-instruct-q4_k_m.gguf".into(),
            sha256: None,
            filename: "qwen2.5-1.5b-instruct-q4_k_m.gguf".into(),
            installed: false,
            partial_bytes: 0,
            recommended: true,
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

fn storage_err(e: std::io::Error) -> LocalFlowError {
    LocalFlowError::Storage(e.to_string())
}

/// Primary URL first, then known read-through mirrors (hf-mirror mirrors huggingface.co
/// exactly, which keeps China/ISP-throttled links working).
fn candidate_urls(primary: &str) -> Vec<String> {
    let mut urls = vec![primary.trim().to_string()];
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

    let client = reqwest::Client::builder()
        .user_agent(concat!(
            "LocalFlow/",
            env!("CARGO_PKG_VERSION"),
            " (+https://github.com/Sami12901/local-flow)"
        ))
        .connect_timeout(Duration::from_secs(20))
        .redirect(reqwest::redirect::Policy::limited(10))
        .build()
        .map_err(|e| LocalFlowError::Network(e.to_string()))?;

    let urls = candidate_urls(&entry.download_url);
    let mut last_error = String::from("could not start the transfer");

    for attempt in 0..DOWNLOAD_ATTEMPTS {
        for url in &urls {
            if cancel.load(Ordering::SeqCst) {
                return Err(LocalFlowError::Asr("Download cancelled".into()));
            }

            let mut existing = tokio::fs::metadata(&part_path)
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

            let resuming = resp.status() == reqwest::StatusCode::PARTIAL_CONTENT;
            if !(resp.status().is_success() || resuming) {
                last_error = format!("{url}: HTTP {}", resp.status());
                continue;
            }
            if !resuming {
                existing = 0;
            }

            let total = if resuming {
                resp.headers()
                    .get(reqwest::header::CONTENT_RANGE)
                    .and_then(|v| v.to_str().ok())
                    .and_then(parse_content_range_total)
                    .unwrap_or(estimated_total.max(existing))
            } else {
                resp.content_length().unwrap_or(estimated_total)
            };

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
            on_progress(downloaded, total.max(downloaded));

            let mut stream = resp;
            loop {
                if cancel.load(Ordering::SeqCst) {
                    let _ = file.flush().await;
                    return Err(LocalFlowError::Asr("Download cancelled".into()));
                }
                match stream.chunk().await {
                    Ok(Some(chunk)) => {
                        file.write_all(&chunk).await.map_err(storage_err)?;
                        downloaded += chunk.len() as u64;
                        if downloaded - last_report >= PROGRESS_STEP_BYTES {
                            last_report = downloaded;
                            on_progress(downloaded, total.max(downloaded));
                        }
                    }
                    Ok(None) => break,
                    // Transport hiccup: keep the bytes we have, the next pass resumes.
                    Err(_) => break,
                }
            }
            let _ = file.flush().await;
            drop(file);

            let have = tokio::fs::metadata(&part_path)
                .await
                .map(|m| m.len())
                .unwrap_or(0);

            // A complete transfer is at least the announced length; some CDNs omit it.
            let complete = if total > 0 {
                have >= total
            } else {
                have > 0 && have >= estimated_total / 2
            };

            if !complete {
                last_error =
                    format!("{url}: incomplete transfer ({have} of {total} bytes) — will resume");
                continue;
            }

            if let Some(expected) = &entry.sha256 {
                let bytes = tokio::fs::read(&part_path).await.map_err(storage_err)?;
                let digest = hex::encode(Sha256::digest(&bytes));
                if !digest.eq_ignore_ascii_case(expected) {
                    let _ = tokio::fs::remove_file(&part_path).await;
                    last_error = format!("{}: checksum mismatch", entry.filename);
                    continue;
                }
            }

            on_progress(have, have);
            tokio::fs::rename(&part_path, &final_path)
                .await
                .map_err(storage_err)?;
            return Ok(final_path);
        }

        if attempt + 1 < DOWNLOAD_ATTEMPTS {
            let backoff = Duration::from_millis(750 * (1u64 << attempt).min(8));
            tokio::time::sleep(backoff).await;
        }
    }

    Err(LocalFlowError::Network(format!(
        "Could not download '{}' after {DOWNLOAD_ATTEMPTS} attempts. Last error → {last_error}. \
         Partial data is kept in {} and the download resumes where it stopped.",
        entry.name,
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

    let agc_samples = normalize_whisper_agc(samples_16k);
    let initial_prompt = build_initial_prompt(dictionary_terms);
    let lang_hint = if selected_languages.len() == 1 {
        Some(selected_languages[0].as_str())
    } else {
        None
    };

    match provider {
        AsrProviderConfig::LocalWhisper { model_id, use_gpu } => {
            let model_path = resolve_model_path(models_dir, model_id).ok_or_else(|| {
                LocalFlowError::Asr(format!(
                    "Model '{model_id}' is not downloaded yet. Open Settings -> Models to download it."
                ))
            })?;
            run_local_whisper(&model_path, &agc_samples, lang_hint, &initial_prompt, *use_gpu).await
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
            if let Some(lang) = lang_hint {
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
                .map_err(|e| LocalFlowError::Network(e.to_string()))?;

            if !resp.status().is_success() {
                let status = resp.status();
                let body = resp.text().await.unwrap_or_default();
                return Err(LocalFlowError::Network(format!(
                    "{provider_name} ASR error ({status}): {body}"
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
            if let Some(lang) = lang_hint {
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
                .map_err(|e| LocalFlowError::Network(e.to_string()))?;
            if !resp.status().is_success() {
                let body = resp.text().await.unwrap_or_default();
                return Err(LocalFlowError::Network(format!("Deepgram error: {body}")));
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

pub fn build_initial_prompt(dictionary_terms: &[String]) -> String {
    let terms: Vec<&str> = dictionary_terms
        .iter()
        .map(String::as_str)
        .filter(|s| !s.is_empty())
        .take(200)
        .collect();
    if terms.is_empty() {
        String::new()
    } else {
        format!("Custom vocabulary: {}.", terms.join(", "))
    }
}

pub fn detect_text_language(text: &str) -> Option<String> {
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

#[cfg(not(feature = "local-whisper"))]
async fn run_local_whisper(
    model_path: &Path,
    samples_16k: &[f32],
    lang_hint: Option<&str>,
    initial_prompt: &str,
    _use_gpu: bool,
) -> Result<TranscriptionOutput> {
    // Subprocess fallback if `whisper-cli` is present in models_dir or PATH.
    let wav = encode_wav_16k(samples_16k)?;
    let tmp_wav = std::env::temp_dir().join(format!("local_flow_{}.wav", std::process::id()));
    tokio::fs::write(&tmp_wav, &wav)
        .await
        .map_err(|e| LocalFlowError::Asr(e.to_string()))?;

    let cli_candidates = [
        model_path
            .parent()
            .map(|p| {
                p.join(if cfg!(windows) {
                    "whisper-cli.exe"
                } else {
                    "whisper-cli"
                })
            })
            .unwrap_or_default(),
        PathBuf::from(if cfg!(windows) {
            "whisper-cli.exe"
        } else {
            "whisper-cli"
        }),
    ];

    let mut args = vec![
        "-m".to_string(),
        model_path.to_string_lossy().to_string(),
        "-f".to_string(),
        tmp_wav.to_string_lossy().to_string(),
        "-nt".to_string(),
        "-np".to_string(),
    ];
    if let Some(l) = lang_hint {
        args.push("-l".to_string());
        args.push(l.to_string());
    }
    if !initial_prompt.is_empty() {
        args.push("--prompt".to_string());
        args.push(initial_prompt.to_string());
    }

    for bin in cli_candidates {
        if let Ok(output) = tokio::process::Command::new(&bin)
            .args(&args)
            .output()
            .await
        {
            let _ = tokio::fs::remove_file(&tmp_wav).await;
            if output.status.success() {
                let text = String::from_utf8_lossy(&output.stdout).trim().to_string();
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
    Err(LocalFlowError::Asr(
        "Built-in whisper-rs feature is disabled and whisper-cli binary was not found. Enable `local-whisper` feature or configure a BYOK provider.".to_string(),
    ))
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
}
