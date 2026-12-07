//! User settings, persisted between runs, and the model backend they describe.

use std::path::PathBuf;
use std::sync::Arc;

use bi_core::backend::ModelBackend;
use bi_llm::{CacheMode, CachingBackend, OllamaBackend, OllamaConfig};
use serde::{Deserialize, Serialize};

use crate::samples::SampleReader;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Engine {
    /// A model served by Ollama on this machine.
    Ollama,
    /// The built-in reader for the bundled samples. No model; demo only.
    SampleReader,
}

impl Engine {
    pub fn label(self) -> &'static str {
        match self {
            Engine::Ollama => "Local model (Ollama)",
            Engine::SampleReader => "Built-in sample reader (demo, bundled samples only)",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub engine: Engine,
    pub ollama: OllamaConfig,
    /// Keep model replies on disk so re-running the same documents is instant.
    pub save_replies: bool,
    /// Also ask the model about high office-visit levels (experimental).
    pub visit_level_question: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            engine: Engine::Ollama,
            ollama: OllamaConfig::default(),
            save_replies: true,
            visit_level_question: false,
        }
    }
}

/// Where saved model replies live: the user's cache directory, never the working directory.
pub fn replies_dir() -> Option<PathBuf> {
    directories::ProjectDirs::from("dev", "BillInvestigator", "BillInvestigator")
        .map(|d| d.cache_dir().join("replies"))
}

impl Settings {
    pub fn options(&self) -> bi_core::pipeline::Options {
        bi_core::pipeline::Options {
            visit_level_question: self.visit_level_question && self.engine == Engine::Ollama,
        }
    }

    pub fn backend(&self) -> Arc<dyn ModelBackend> {
        match self.engine {
            Engine::SampleReader => Arc::new(SampleReader),
            Engine::Ollama => {
                let ollama = OllamaBackend::new(self.ollama.clone());
                match (self.save_replies, replies_dir()) {
                    (true, Some(dir)) => {
                        Arc::new(CachingBackend::new(ollama, dir, CacheMode::Record))
                    }
                    _ => Arc::new(ollama),
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn old_or_partial_settings_load_with_defaults() {
        let s: Settings = serde_json::from_str(r#"{"engine": "SampleReader"}"#).unwrap();
        assert_eq!(s.engine, Engine::SampleReader);
        assert_eq!(s.ollama, OllamaConfig::default());
        assert!(s.save_replies);
    }

    #[test]
    fn backend_names_follow_engine() {
        let mut s = Settings::default();
        s.ollama.model = "m".into();
        assert_eq!(s.backend().name(), "Ollama · m");
        s.engine = Engine::SampleReader;
        assert!(s.backend().name().contains("sample reader"));
    }
}
