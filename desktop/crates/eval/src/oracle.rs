//! A stand-in model that answers from the corpus's ground truth: what a
//! perfect reader would extract. It checks the corpus labels and the whole
//! pipeline (ingest, verification, checks) for every layout, without a model.

use bi_core::backend::{ModelBackend, ModelError, ModelReply, ModelRequest, Usage};
use serde_json::{Value, json};

use crate::corpus::Case;

pub struct Oracle {
    /// (marker unique to the file, kind, truth), longest markers first so a
    /// claim id is matched before the account id it contains.
    files: Vec<(String, &'static str, Value)>,
}

impl Oracle {
    pub fn new(cases: &[Case]) -> Self {
        let mut files: Vec<(String, &'static str, Value)> = cases
            .iter()
            .flat_map(|c| {
                c.truth
                    .iter()
                    .map(|(kind, marker, truth)| (marker.clone(), *kind, truth.clone()))
            })
            .collect();
        files.sort_by_key(|(m, _, _)| std::cmp::Reverse(m.len()));
        Oracle { files }
    }

    fn find(&self, prompt: &str) -> Option<&(String, &'static str, Value)> {
        // Markers are whole tokens like SAMPLE-E001; "SAMPLE-E0011" must not match "SAMPLE-E001".
        self.files.iter().find(|(m, _, _)| {
            prompt.match_indices(m.as_str()).any(|(i, _)| {
                let after = prompt[i + m.len()..].chars().next();
                !after.is_some_and(|c| c.is_ascii_alphanumeric())
            })
        })
    }
}

impl ModelBackend for Oracle {
    fn name(&self) -> String {
        "Oracle (ground truth, no model)".into()
    }

    fn complete_json(&self, req: &ModelRequest) -> Result<ModelReply, ModelError> {
        let Some((_, kind, truth)) = self.find(&req.prompt) else {
            return Err(ModelError::Unsupported(
                "the oracle only reads the generated corpus".into(),
            ));
        };
        let json = match req.task.as_str() {
            "classify" => json!({ "kind": kind }),
            "extract_bill" | "extract_eob" => truth.clone(),
            _ => {
                return Err(ModelError::Unsupported(format!(
                    "the oracle can't answer {}",
                    req.task
                )));
            }
        };
        Ok(ModelReply {
            json,
            usage: Usage {
                calls: 1,
                ..Default::default()
            },
        })
    }
}
