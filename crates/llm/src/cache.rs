//! Record/replay cache around any [`ModelBackend`].
//!
//! The key is a SHA-256 of the backend name and the full request, so a change
//! to the model, prompt, document text or schema is a different entry.

use std::path::{Path, PathBuf};
use std::str::FromStr;

use bi_core::backend::{ModelBackend, ModelError, ModelReply, ModelRequest};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CacheMode {
    /// Always call the model; never read or write the cache.
    Live,
    /// Use a recorded reply when there is one; otherwise call the model and record it.
    Record,
    /// Only recorded replies; a miss is an error. No model needed.
    Replay,
}

impl FromStr for CacheMode {
    type Err = String;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "live" => Ok(CacheMode::Live),
            "record" => Ok(CacheMode::Record),
            "replay" => Ok(CacheMode::Replay),
            other => Err(format!(
                "unknown cache mode {other:?} (use live, record or replay)"
            )),
        }
    }
}

pub struct CachingBackend<B> {
    inner: B,
    dir: PathBuf,
    mode: CacheMode,
    /// Name used in the key; replay needs it without a live backend.
    key_name: String,
}

impl<B: ModelBackend> CachingBackend<B> {
    pub fn new(inner: B, dir: impl Into<PathBuf>, mode: CacheMode) -> Self {
        let key_name = inner.name();
        CachingBackend {
            inner,
            dir: dir.into(),
            mode,
            key_name,
        }
    }

    pub fn key(&self, req: &ModelRequest) -> String {
        let payload = serde_json::json!({"backend": self.key_name, "request": req});
        hex::encode(Sha256::digest(payload.to_string().as_bytes()))
    }

    fn path(&self, key: &str) -> PathBuf {
        self.dir.join(format!("{key}.json"))
    }
}

fn read(path: &Path) -> Option<ModelReply> {
    serde_json::from_slice(&std::fs::read(path).ok()?).ok()
}

fn write_atomic(path: &Path, reply: &ModelReply) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, serde_json::to_vec_pretty(reply)?)?;
    std::fs::rename(tmp, path)
}

impl<B: ModelBackend> ModelBackend for CachingBackend<B> {
    fn name(&self) -> String {
        self.inner.name()
    }

    fn complete_json(&self, req: &ModelRequest) -> Result<ModelReply, ModelError> {
        if self.mode == CacheMode::Live {
            return self.inner.complete_json(req);
        }
        let path = self.path(&self.key(req));
        if let Some(hit) = read(&path) {
            return Ok(hit);
        }
        if self.mode == CacheMode::Replay {
            return Err(ModelError::CacheMiss);
        }
        let reply = self.inner.complete_json(req)?;
        // A failed write loses only the cache entry, not the answer.
        let _ = write_atomic(&path, &reply);
        Ok(reply)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bi_core::backend::Usage;
    use serde_json::json;
    use std::sync::atomic::{AtomicU64, Ordering};

    struct Counting(AtomicU64);
    impl ModelBackend for Counting {
        fn name(&self) -> String {
            "counting".into()
        }
        fn complete_json(&self, req: &ModelRequest) -> Result<ModelReply, ModelError> {
            let n = self.0.fetch_add(1, Ordering::SeqCst);
            Ok(ModelReply {
                json: json!({"n": n, "prompt": req.prompt}),
                usage: Usage::default(),
            })
        }
    }

    fn req(prompt: &str) -> ModelRequest {
        ModelRequest {
            task: "t".into(),
            system: "s".into(),
            prompt: prompt.into(),
            schema: json!({}),
        }
    }

    #[test]
    fn record_then_replay() {
        let dir = tempfile::tempdir().unwrap();
        let rec = CachingBackend::new(Counting(AtomicU64::new(0)), dir.path(), CacheMode::Record);
        let first = rec.complete_json(&req("a")).unwrap();
        let again = rec.complete_json(&req("a")).unwrap();
        assert_eq!(first, again, "second call is a cache hit");
        assert_eq!(rec.inner.0.load(Ordering::SeqCst), 1);

        let replay =
            CachingBackend::new(Counting(AtomicU64::new(100)), dir.path(), CacheMode::Replay);
        assert_eq!(replay.complete_json(&req("a")).unwrap(), first);
        assert_eq!(
            replay.complete_json(&req("b")).unwrap_err(),
            ModelError::CacheMiss
        );
        assert_eq!(
            replay.inner.0.load(Ordering::SeqCst),
            100,
            "replay never calls the model"
        );
    }

    #[test]
    fn live_never_touches_the_cache() {
        let dir = tempfile::tempdir().unwrap();
        let live = CachingBackend::new(Counting(AtomicU64::new(0)), dir.path(), CacheMode::Live);
        live.complete_json(&req("a")).unwrap();
        live.complete_json(&req("a")).unwrap();
        assert_eq!(live.inner.0.load(Ordering::SeqCst), 2);
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
    }

    #[test]
    fn key_covers_every_request_field() {
        let dir = tempfile::tempdir().unwrap();
        let c = CachingBackend::new(Counting(AtomicU64::new(0)), dir.path(), CacheMode::Record);
        let base = req("a");
        let mut keys = vec![c.key(&base)];
        let mut r = base.clone();
        r.task = "u".into();
        keys.push(c.key(&r));
        let mut r = base.clone();
        r.system = "x".into();
        keys.push(c.key(&r));
        let mut r = base.clone();
        r.schema = json!({"type": "object"});
        keys.push(c.key(&r));
        keys.push(c.key(&req("b")));
        let unique: std::collections::BTreeSet<_> = keys.iter().collect();
        assert_eq!(unique.len(), keys.len());
        assert_eq!(c.key(&base), c.key(&req("a")), "deterministic");
    }

    #[test]
    fn cache_mode_parses() {
        assert_eq!("Replay".parse::<CacheMode>().unwrap(), CacheMode::Replay);
        assert!("sometimes".parse::<CacheMode>().is_err());
    }
}
