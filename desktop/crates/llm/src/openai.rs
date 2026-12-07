//! A [`ModelBackend`] for local servers that speak the OpenAI chat API:
//! llama.cpp's `llama-server`, LM Studio, vLLM, LocalAI and others.
//!
//! Uses `/chat/completions` with `response_format: json_schema`. Requests
//! never go through an HTTP proxy.

use std::time::Duration;

use bi_core::backend::{ModelBackend, ModelError, ModelReply, ModelRequest, Usage};
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::ollama::{agent, base, transport, unreachable};

pub const DEFAULT_URL: &str = "http://127.0.0.1:8080/v1";

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct OpenAiConfig {
    /// Base URL including `/v1`, e.g. `http://127.0.0.1:1234/v1` for LM Studio.
    pub base_url: String,
    /// Model name as the server knows it. Many single-model servers ignore it.
    pub model: String,
    pub timeout_secs: u64,
}

impl Default for OpenAiConfig {
    fn default() -> Self {
        OpenAiConfig {
            base_url: DEFAULT_URL.into(),
            model: "local-model".into(),
            timeout_secs: 600,
        }
    }
}

pub struct OpenAiBackend {
    config: OpenAiConfig,
    agent: ureq::Agent,
}

#[derive(Deserialize)]
struct Completion {
    choices: Vec<Choice>,
    #[serde(default)]
    usage: Option<CompletionUsage>,
}

#[derive(Deserialize)]
struct Choice {
    message: Message,
}

#[derive(Deserialize)]
struct Message {
    #[serde(default)]
    content: Option<String>,
}

#[derive(Deserialize)]
struct CompletionUsage {
    #[serde(default)]
    prompt_tokens: u64,
    #[serde(default)]
    completion_tokens: u64,
}

/// Strip a ```json fence some servers add around structured output.
fn unfence(s: &str) -> &str {
    let t = s.trim();
    t.strip_prefix("```json")
        .or_else(|| t.strip_prefix("```"))
        .and_then(|r| r.strip_suffix("```"))
        .map_or(t, str::trim)
}

fn error_message(text: &str) -> String {
    let v: serde_json::Value = serde_json::from_str(text).unwrap_or_default();
    v.pointer("/error/message")
        .or_else(|| v.get("error"))
        .and_then(|m| m.as_str())
        .map_or_else(|| text.trim().to_string(), str::to_string)
}

impl OpenAiBackend {
    pub fn new(config: OpenAiConfig) -> Self {
        let agent = agent(Duration::from_secs(config.timeout_secs));
        OpenAiBackend { config, agent }
    }
}

impl ModelBackend for OpenAiBackend {
    fn name(&self) -> String {
        format!("Local server · {}", self.config.model)
    }

    fn complete_json(&self, req: &ModelRequest) -> Result<ModelReply, ModelError> {
        let url = format!("{}/chat/completions", base(&self.config.base_url));
        let body = json!({
            "model": self.config.model,
            "messages": [
                {"role": "system", "content": req.system},
                {"role": "user", "content": req.prompt},
            ],
            "temperature": 0,
            "max_tokens": crate::ollama::MAX_OUTPUT_TOKENS,
            "stream": false,
            "response_format": {
                "type": "json_schema",
                "json_schema": {"name": req.task, "schema": req.schema},
            },
        });
        let mut resp = self
            .agent
            .post(&url)
            .send_json(body)
            .map_err(|e| transport(&self.config.base_url, self.config.timeout_secs, e))?;
        let status = resp.status().as_u16();
        let text = resp
            .body_mut()
            .read_to_string()
            .map_err(|e| transport(&self.config.base_url, self.config.timeout_secs, e))?;
        if status != 200 {
            return Err(ModelError::Server(format!(
                "HTTP {status}: {}",
                error_message(&text)
            )));
        }
        let done: Completion = serde_json::from_str(&text)
            .map_err(|e| ModelError::Server(format!("unexpected response: {e}")))?;
        let content = done
            .choices
            .into_iter()
            .next()
            .and_then(|c| c.message.content)
            .unwrap_or_default();
        let json = serde_json::from_str(unfence(&content)).map_err(|e| ModelError::BadOutput {
            task: req.task.clone(),
            reason: e.to_string(),
        })?;
        let usage = done.usage.map_or(
            Usage {
                calls: 1,
                ..Default::default()
            },
            |u| Usage {
                input_tokens: u.prompt_tokens,
                output_tokens: u.completion_tokens,
                calls: 1,
            },
        );
        Ok(ModelReply { json, usage })
    }
}

#[derive(Deserialize)]
struct ModelList {
    data: Vec<ModelEntry>,
}

#[derive(Deserialize)]
struct ModelEntry {
    id: String,
}

/// Models the server at `base_url` offers, sorted.
pub fn list_openai_models(base_url: &str) -> Result<Vec<String>, ModelError> {
    let url = format!("{}/models", base(base_url));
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
    let list: ModelList = resp
        .body_mut()
        .read_json()
        .map_err(|e| ModelError::Server(e.to_string()))?;
    let mut ids: Vec<String> = list.data.into_iter().map(|m| m.id).collect();
    ids.sort();
    Ok(ids)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testserver::TestServer;

    fn req() -> ModelRequest {
        ModelRequest {
            task: "classify".into(),
            system: "sys".into(),
            prompt: "doc".into(),
            schema: json!({"type": "object"}),
        }
    }

    fn backend(url: &str) -> OpenAiBackend {
        OpenAiBackend::new(OpenAiConfig {
            base_url: url.into(),
            model: "qwen".into(),
            ..Default::default()
        })
    }

    fn completion(content: &str) -> String {
        json!({"choices": [{"message": {"role": "assistant", "content": content}}],
               "usage": {"prompt_tokens": 30, "completion_tokens": 5}})
        .to_string()
    }

    #[test]
    fn sends_json_schema_and_parses_reply() {
        let server = TestServer::start(vec![(200, completion("{\"kind\": \"eob\"}"))]);
        let reply = backend(&format!("{}/v1", server.url()))
            .complete_json(&req())
            .unwrap();
        assert_eq!(reply.json, json!({"kind": "eob"}));
        assert_eq!(
            reply.usage,
            Usage {
                input_tokens: 30,
                output_tokens: 5,
                calls: 1
            }
        );
        let r = &server.requests()[0];
        assert_eq!(
            (r.method.as_str(), r.path.as_str()),
            ("POST", "/v1/chat/completions")
        );
        let body: serde_json::Value = serde_json::from_str(&r.body).unwrap();
        assert_eq!(body["response_format"]["type"], "json_schema");
        assert_eq!(body["response_format"]["json_schema"]["name"], "classify");
        assert_eq!(
            body["response_format"]["json_schema"]["schema"],
            json!({"type": "object"})
        );
        assert_eq!(body["model"], "qwen");
        assert_eq!(body["max_tokens"], crate::ollama::MAX_OUTPUT_TOKENS);
    }

    #[test]
    fn fenced_json_is_accepted() {
        let server = TestServer::start(vec![(
            200,
            completion("```json\n{\"kind\": \"bill\"}\n```"),
        )]);
        let reply = backend(&server.url()).complete_json(&req()).unwrap();
        assert_eq!(reply.json, json!({"kind": "bill"}));
    }

    #[test]
    fn errors_are_reported() {
        let server = TestServer::start(vec![
            (
                400,
                json!({"error": {"message": "context too long"}}).to_string(),
            ),
            (200, completion("not json")),
        ]);
        let b = backend(&server.url());
        assert_eq!(
            b.complete_json(&req()).unwrap_err(),
            ModelError::Server("HTTP 400: context too long".into())
        );
        assert!(matches!(
            b.complete_json(&req()).unwrap_err(),
            ModelError::BadOutput { .. }
        ));
    }

    #[test]
    fn lists_models() {
        let server = TestServer::start(vec![(
            200,
            json!({"data": [{"id": "b"}, {"id": "a"}]}).to_string(),
        )]);
        assert_eq!(
            list_openai_models(&format!("{}/v1/", server.url())).unwrap(),
            vec!["a", "b"]
        );
        assert_eq!(server.requests()[0].path, "/v1/models");
    }
}
