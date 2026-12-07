//! Model backends for Bill Investigator: a local Ollama server, and a
//! record/replay cache so tests and demos run without a model.

pub mod cache;
pub mod ollama;

#[cfg(test)]
mod testserver;

pub use cache::{CacheMode, CachingBackend};
pub use ollama::{OllamaBackend, OllamaConfig, list_models};
