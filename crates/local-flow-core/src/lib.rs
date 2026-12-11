pub mod config;
pub mod models;
pub mod shortcuts;

pub use config::*;
pub use models::*;
pub use shortcuts::*;

use thiserror::Error;

/// Top-level error type shared across Local Flow core crates.
#[derive(Debug, Error)]
pub enum LocalFlowError {
    #[error("configuration error: {0}")]
    Config(String),
    #[error("storage error: {0}")]
    Storage(String),
    #[error("audio error: {0}")]
    Audio(String),
    #[error("ASR inference error: {0}")]
    Asr(String),
    #[error("LLM formatting error: {0}")]
    Llm(String),
    #[error("platform integration error: {0}")]
    Platform(String),
    #[error("network error: {0}")]
    Network(String),
    #[error("validation error: {0}")]
    Validation(String),
}

pub type Result<T> = std::result::Result<T, LocalFlowError>;
