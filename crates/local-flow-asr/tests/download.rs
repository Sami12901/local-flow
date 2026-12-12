//! End-to-end checks for the resumable model downloader.
//!
//! The network tests are `#[ignore]` by default. Run them with:
//!
//! ```text
//! cargo test -p local-flow-asr --test download -- --ignored --nocapture
//! ```

use local_flow_asr::{builtin_model_catalog, delete_model, download_model_resumable};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;

fn tmp_dir(tag: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("local-flow-dl-test-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// Minimal blocking executor so the tests need no extra runtime dependency.
fn block_on<F>(fut: F) -> F::Output
where
    F: std::future::Future + Send + 'static,
    F::Output: Send + 'static,
{
    use std::sync::mpsc;
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("tokio runtime");
        let _ = tx.send(runtime.block_on(fut));
    });
    rx.recv().expect("worker thread panicked")
}

#[test]
fn catalog_reports_partial_bytes() {
    let dir = tmp_dir("catalog");
    std::fs::write(dir.join("ggml-base-q5_1.bin.part"), vec![0u8; 4096]).unwrap();

    let entry = builtin_model_catalog(&dir)
        .into_iter()
        .find(|m| m.id == "whisper-base-q5_1")
        .expect("base model must be in the catalog");

    assert!(!entry.installed, "a .part file is not an installed model");
    assert_eq!(entry.partial_bytes, 4096);

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn cancel_before_start_fails_fast() {
    let dir = tmp_dir("cancel");
    let owned = dir.clone();
    let flag = Arc::new(AtomicBool::new(true));
    let res = block_on(async move {
        download_model_resumable(&owned, "silero-vad-v5", flag, |_, _| {}).await
    });
    assert!(res.is_err(), "a pre-cancelled download must not succeed");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
#[ignore = "downloads ~2 MB from the network"]
fn downloads_small_model_and_reports_progress() {
    let dir = tmp_dir("real");
    let owned = dir.clone();
    let events = Arc::new(AtomicUsize::new(0));
    let counter = Arc::clone(&events);

    let path = block_on(async move {
        download_model_resumable(&owned, "silero-vad-v5", Arc::new(AtomicBool::new(false)), {
            move |_done, _total| {
                // The very first callback fires before any byte lands, which is
                // what lets the UI show "Connecting…" immediately.
                counter.fetch_add(1, Ordering::Relaxed);
            }
        })
        .await
    })
    .expect("silero vad should download");

    let size = std::fs::metadata(&path).unwrap().len();
    assert!(size > 1_500_000, "downloaded file is too small: {size}");
    assert!(
        events.load(Ordering::Relaxed) > 0,
        "progress was never reported"
    );
    assert!(
        !std::path::Path::new(&format!("{}.part", path.display())).exists(),
        "the .part file must be renamed after success"
    );

    // A second call for an installed model is a no-op, not a re-download.
    let owned = dir.clone();
    let again = block_on(async move {
        download_model_resumable(
            &owned,
            "silero-vad-v5",
            Arc::new(AtomicBool::new(false)),
            |_, _| {},
        )
        .await
    })
    .expect("re-download of an installed model should succeed");
    assert_eq!(again, path);

    let owned = dir.clone();
    block_on(async move { delete_model(&owned, "silero-vad-v5").await }).expect("delete");
    assert!(!path.exists(), "delete must remove the model file");

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
#[ignore = "downloads ~30 MB from the network"]
fn resumes_a_truncated_download() {
    let dir = tmp_dir("resume");
    // Pretend the previous attempt died after 5 MB.
    let part = dir.join("ggml-tiny-q5_1.bin.part");
    std::fs::write(&part, vec![0u8; 5 * 1024 * 1024]).unwrap();

    let owned = dir.clone();
    let path = block_on(async move {
        download_model_resumable(
            &owned,
            "whisper-tiny-q5_1",
            Arc::new(AtomicBool::new(false)),
            |_, _| {},
        )
        .await
    })
    .expect("tiny should download");

    let size = std::fs::metadata(&path).unwrap().len();
    // The real file is ~32.1 MB; a resumed transfer must reach it, not restart at 5 MB.
    assert!(
        size > 30_000_000,
        "resume produced a truncated file: {size}"
    );
    assert!(!part.exists());

    let _ = std::fs::remove_dir_all(&dir);
}
