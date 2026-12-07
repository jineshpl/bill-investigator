//! The interface to a language model. Core defines it; `bi-llm` implements it
//! for a local Ollama server, and tests use scripted fakes.

use serde::{Deserialize, Serialize};
use thiserror::Error;

/// One structured-output request: the reply must be JSON matching `schema`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ModelRequest {
    /// Short label for logs and the cache, e.g. "classify" or "extract_bill".
    pub task: String,
    pub system: String,
    pub prompt: String,
    /// JSON Schema the reply must follow.
    pub schema: serde_json::Value,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Usage {
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub calls: u64,
}

impl std::ops::AddAssign for Usage {
    fn add_assign(&mut self, o: Self) {
        self.input_tokens += o.input_tokens;
        self.output_tokens += o.output_tokens;
        self.calls += o.calls;
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ModelReply {
    pub json: serde_json::Value,
    pub usage: Usage,
}

#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum ModelError {
    #[error(
        "the local model server is not reachable at {url}. Is the model server (e.g. Ollama) running? ({reason})"
    )]
    Unreachable { url: String, reason: String },
    #[error("the model {model} is not installed. Run `ollama pull {model}`")]
    ModelMissing { model: String },
    #[error(
        "the model took longer than {secs} seconds to answer. Try a smaller model, or raise the timeout in Settings"
    )]
    Timeout { secs: u64 },
    #[error("the model server returned an error: {0}")]
    Server(String),
    #[error("the model's reply was not valid JSON for {task}: {reason}")]
    BadOutput { task: String, reason: String },
    #[error("no recorded reply for this request (replay mode). Run with recording or live mode")]
    CacheMiss,
    /// The backend cannot handle this input at all; the message is shown as is.
    #[error("{0}")]
    Unsupported(String),
    #[error("cancelled")]
    Cancelled,
}

pub trait ModelBackend: Send + Sync {
    /// A short human-readable name, e.g. "Ollama · llama3.2:3b".
    fn name(&self) -> String;
    fn complete_json(&self, req: &ModelRequest) -> Result<ModelReply, ModelError>;
}

impl<T: ModelBackend + ?Sized> ModelBackend for Box<T> {
    fn name(&self) -> String {
        (**self).name()
    }
    fn complete_json(&self, req: &ModelRequest) -> Result<ModelReply, ModelError> {
        (**self).complete_json(req)
    }
}

impl<T: ModelBackend + ?Sized> ModelBackend for std::sync::Arc<T> {
    fn name(&self) -> String {
        (**self).name()
    }
    fn complete_json(&self, req: &ModelRequest) -> Result<ModelReply, ModelError> {
        (**self).complete_json(req)
    }
}
