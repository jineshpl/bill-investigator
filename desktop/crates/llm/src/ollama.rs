//! A [`ModelBackend`] for a local Ollama server.
//!
//! Uses `/api/chat` with a JSON Schema in `format`, so the model's reply is
//! constrained to the extraction schema. Requests never go through an HTTP
//! proxy: documents stay on this machine.

use std::time::Duration;

use bi_core::backend::{ModelBackend, ModelError, ModelReply, ModelRequest, Usage};
use serde::{Deserialize, Serialize};
use serde_json::json;

pub const DEFAULT_URL: &str = "http://127.0.0.1:11434";
/// Longest reply a model may write. A page of line items needs far less.
pub const MAX_OUTPUT_TOKENS: u32 = 4096;
/// Measured with bi-eval: see docs/eval-results.md.
pub const DEFAULT_MODEL: &str = "qwen2.5:3b-instruct";

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OllamaConfig {
    pub base_url: String,
    pub model: String,
    /// Context window to request. Bills need more than Ollama's default.
    pub num_ctx: u32,
    pub timeout_secs: u64,
}

impl Default for OllamaConfig {
    fn default() -> Self {
        OllamaConfig {
            base_url: DEFAULT_URL.into(),
            model: DEFAULT_MODEL.into(),
            num_ctx: 16384,
            timeout_secs: 600,
        }
    }
}

pub struct OllamaBackend {
    config: OllamaConfig,
    agent: ureq::Agent,
}

pub(crate) fn agent(timeout: Duration) -> ureq::Agent {
    ureq::Agent::config_builder()
        .timeout_global(Some(timeout))
        .http_status_as_error(false)
        .proxy(None)
        .build()
        .new_agent()
}

pub(crate) fn base(url: &str) -> &str {
    url.trim_end_matches('/')
}

#[derive(Deserialize)]
struct ChatResponse {
    message: ChatMessage,
    #[serde(default)]
    prompt_eval_count: u64,
    #[serde(default)]
    eval_count: u64,
}

#[derive(Deserialize)]
struct ChatMessage {
    content: String,
}

#[derive(Deserialize)]
struct ErrorBody {
    error: String,
}

impl OllamaBackend {
    pub fn new(config: OllamaConfig) -> Self {
        let agent = agent(Duration::from_secs(config.timeout_secs));
        OllamaBackend { config, agent }
    }

    pub fn config(&self) -> &OllamaConfig {
        &self.config
    }

    fn request_body(&self, req: &ModelRequest) -> serde_json::Value {
        json!({
            "model": self.config.model,
            "messages": [
                {"role": "system", "content": req.system},
                {"role": "user", "content": req.prompt},
            ],
            "stream": false,
            "format": req.schema,
            // A cap on output stops a looping model long before the timeout.
            "options": {"temperature": 0, "num_ctx": self.config.num_ctx, "num_predict": MAX_OUTPUT_TOKENS},
        })
    }
}

/// A transport error: a timeout, or the server not answering at all.
pub(crate) fn transport(url: &str, secs: u64, e: ureq::Error) -> ModelError {
    match e {
        ureq::Error::Timeout(_) => ModelError::Timeout { secs },
        other => unreachable(url, other),
    }
}

pub(crate) fn unreachable(url: &str, e: impl std::fmt::Display) -> ModelError {
    ModelError::Unreachable {
        url: url.into(),
        reason: e.to_string(),
    }
}

impl ModelBackend for OllamaBackend {
    fn name(&self) -> String {
        format!("Ollama · {}", self.config.model)
    }

    fn complete_json(&self, req: &ModelRequest) -> Result<ModelReply, ModelError> {
        let url = format!("{}/api/chat", base(&self.config.base_url));
        let mut resp = self
            .agent
            .post(&url)
            .send_json(self.request_body(req))
            .map_err(|e| transport(&self.config.base_url, self.config.timeout_secs, e))?;
        let status = resp.status().as_u16();
        let text = resp
            .body_mut()
            .read_to_string()
            .map_err(|e| transport(&self.config.base_url, self.config.timeout_secs, e))?;
        if status != 200 {
            let msg = serde_json::from_str::<ErrorBody>(&text)
                .map(|b| b.error)
                .unwrap_or(text);
            if status == 404 && msg.contains("not found") {
                return Err(ModelError::ModelMissing {
                    model: self.config.model.clone(),
                });
            }
            return Err(ModelError::Server(format!("HTTP {status}: {msg}")));
        }
        let chat: ChatResponse = serde_json::from_str(&text)
            .map_err(|e| ModelError::Server(format!("unexpected response: {e}")))?;
        let json = serde_json::from_str(chat.message.content.trim()).map_err(|e| {
            ModelError::BadOutput {
                task: req.task.clone(),
                reason: e.to_string(),
            }
        })?;
        Ok(ModelReply {
            json,
            usage: Usage {
                input_tokens: chat.prompt_eval_count,
                output_tokens: chat.eval_count,
                calls: 1,
            },
        })
    }
}

#[derive(Deserialize)]
struct Tags {
    models: Vec<TagModel>,
}

#[derive(Deserialize)]
struct TagModel {
    name: String,
}

/// Models installed on the Ollama server at `base_url`, sorted by name.
pub fn list_models(base_url: &str) -> Result<Vec<String>, ModelError> {
    let url = format!("{}/api/tags", base(base_url));
    let mut resp = agent(Duration::from_secs(5))
        .get(&url)
        .call()
        .map_err(|e| unreachable(base_url, e))?;
    if resp.status().as_u16() != 200 {
        return Err(ModelError::Server(format!(
            "HTTP {}",
            resp.status().as_u16()
        )));
    }
    let tags: Tags = resp
        .body_mut()
        .read_json()
        .map_err(|e| ModelError::Server(e.to_string()))?;
    let mut names: Vec<String> = tags.models.into_iter().map(|m| m.name).collect();
    names.sort();
    Ok(names)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testserver::TestServer;

    fn req() -> ModelRequest {
        ModelRequest {
            task: "classify".into(),
            system: "sys".into(),
            prompt: "doc text".into(),
            schema: json!({"type": "object", "properties": {"kind": {"type": "string"}}}),
        }
    }

    fn backend(url: &str) -> OllamaBackend {
        OllamaBackend::new(OllamaConfig {
            base_url: url.into(),
            model: "test-model".into(),
            ..Default::default()
        })
    }

    #[test]
    fn sends_schema_and_parses_json_reply() {
        let server = TestServer::start(vec![(
            200,
            json!({"message": {"role": "assistant", "content": "{\"kind\": \"bill\"}"},
                   "done": true, "prompt_eval_count": 120, "eval_count": 7})
            .to_string(),
        )]);
        let reply = backend(&server.url()).complete_json(&req()).unwrap();
        assert_eq!(reply.json, json!({"kind": "bill"}));
        assert_eq!(
            reply.usage,
            Usage {
                input_tokens: 120,
                output_tokens: 7,
                calls: 1
            }
        );
        let sent = server.requests();
        assert_eq!(sent.len(), 1);
        assert_eq!(
            (sent[0].method.as_str(), sent[0].path.as_str()),
            ("POST", "/api/chat")
        );
        let body: serde_json::Value = serde_json::from_str(&sent[0].body).unwrap();
        assert_eq!(body["model"], "test-model");
        assert_eq!(body["stream"], false);
        assert_eq!(body["format"], req().schema);
        assert_eq!(body["messages"][1]["content"], "doc text");
        assert_eq!(body["options"]["temperature"], 0);
        assert_eq!(body["options"]["num_predict"], MAX_OUTPUT_TOKENS);
    }

    #[test]
    fn non_json_content_is_bad_output() {
        let server = TestServer::start(vec![(
            200,
            json!({"message": {"content": "Sure! Here it is"}}).to_string(),
        )]);
        let err = backend(&server.url()).complete_json(&req()).unwrap_err();
        assert!(matches!(err, ModelError::BadOutput { .. }), "{err:?}");
    }

    #[test]
    fn missing_model_is_reported_with_pull_hint() {
        let server = TestServer::start(vec![(
            404,
            json!({"error": "model \"test-model\" not found, try pulling it first"}).to_string(),
        )]);
        let err = backend(&server.url()).complete_json(&req()).unwrap_err();
        assert_eq!(
            err,
            ModelError::ModelMissing {
                model: "test-model".into()
            }
        );
        assert!(err.to_string().contains("ollama pull test-model"));
    }

    #[test]
    fn server_errors_carry_the_message() {
        let server = TestServer::start(vec![(500, json!({"error": "out of memory"}).to_string())]);
        let err = backend(&server.url()).complete_json(&req()).unwrap_err();
        assert_eq!(err, ModelError::Server("HTTP 500: out of memory".into()));
    }

    #[test]
    fn slow_server_is_a_timeout_not_unreachable() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        // Accept and hold the connection without answering.
        let hold = std::thread::spawn(move || {
            let c = listener.accept();
            std::thread::sleep(std::time::Duration::from_secs(3));
            drop(c);
        });
        let b = OllamaBackend::new(OllamaConfig {
            base_url: format!("http://127.0.0.1:{port}"),
            model: "m".into(),
            timeout_secs: 1,
            ..Default::default()
        });
        let err = b.complete_json(&req()).unwrap_err();
        assert_eq!(err, ModelError::Timeout { secs: 1 });
        assert!(err.to_string().contains("longer than 1 seconds"));
        hold.join().unwrap();
    }

    #[test]
    fn unreachable_server_is_reported() {
        // Bind and drop a listener to get a port nothing listens on.
        let port = std::net::TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        let err = backend(&format!("http://127.0.0.1:{port}"))
            .complete_json(&req())
            .unwrap_err();
        assert!(matches!(err, ModelError::Unreachable { .. }), "{err:?}");
        assert!(
            err.to_string()
                .contains("Is the model server (e.g. Ollama) running?")
        );
    }

    #[test]
    fn lists_installed_models() {
        let server = TestServer::start(vec![(
            200,
            json!({"models": [{"name": "qwen2.5:7b-instruct"}, {"name": "llama3.2:3b"}]})
                .to_string(),
        )]);
        assert_eq!(
            list_models(&format!("{}/", server.url())).unwrap(),
            vec!["llama3.2:3b", "qwen2.5:7b-instruct"]
        );
        let r = &server.requests()[0];
        assert_eq!((r.method.as_str(), r.path.as_str()), ("GET", "/api/tags"));
    }
}
