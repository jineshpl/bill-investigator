//! read → classify → extract → verify → check.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};

use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::backend::{ModelBackend, ModelError, Usage};
use crate::checks::run_checks;
use crate::extract::{classify_request, extract_document, parse_kind};
use crate::ingest::{IngestError, load_document};
use crate::model::{Case, Document};
use crate::verify::verify_case;

/// What the pipeline is doing, for progress display.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Stage {
    Reading { name: String },
    Classifying { name: String },
    Extracting { name: String, page: u32, pages: u32 },
    Checking,
}

impl std::fmt::Display for Stage {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Stage::Reading { name } => write!(f, "Reading {name}…"),
            Stage::Classifying { name } => write!(f, "Identifying {name}…"),
            Stage::Extracting { name, page, pages } => {
                write!(f, "Reading line items in {name} (page {page} of {pages})…")
            }
            Stage::Checking => write!(f, "Checking the numbers…"),
        }
    }
}

#[derive(Debug, Error)]
pub enum PipelineError {
    #[error("no documents to investigate")]
    NoDocuments,
    #[error(transparent)]
    Ingest(#[from] IngestError),
    #[error(transparent)]
    Model(ModelError),
    #[error("cancelled")]
    Cancelled,
}

impl From<ModelError> for PipelineError {
    fn from(e: ModelError) -> Self {
        match e {
            ModelError::Cancelled => PipelineError::Cancelled,
            other => PipelineError::Model(other),
        }
    }
}

/// The result of an investigation.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Investigation {
    pub case: Case,
    pub usage: Usage,
    /// Which model produced the extraction.
    pub backend: String,
}

/// Read files from disk, then investigate them.
pub fn investigate_files(
    paths: &[PathBuf],
    backend: &dyn ModelBackend,
    on_stage: &mut dyn FnMut(Stage),
    cancel: &AtomicBool,
) -> Result<Investigation, PipelineError> {
    let mut docs = vec![];
    for (i, path) in paths.iter().enumerate() {
        check(cancel)?;
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        on_stage(Stage::Reading { name });
        docs.push(load_document(path, &format!("doc{}", i + 1))?);
    }
    investigate_documents(docs, backend, on_stage, cancel)
}

fn check(cancel: &AtomicBool) -> Result<(), PipelineError> {
    if cancel.load(Ordering::Relaxed) {
        Err(PipelineError::Cancelled)
    } else {
        Ok(())
    }
}

/// Investigate documents already in memory.
pub fn investigate_documents(
    mut docs: Vec<Document>,
    backend: &dyn ModelBackend,
    on_stage: &mut dyn FnMut(Stage),
    cancel: &AtomicBool,
) -> Result<Investigation, PipelineError> {
    if docs.is_empty() {
        return Err(PipelineError::NoDocuments);
    }
    let mut usage = Usage::default();
    for doc in &mut docs {
        check(cancel)?;
        on_stage(Stage::Classifying {
            name: doc.name.clone(),
        });
        let reply = backend.complete_json(&classify_request(doc))?;
        usage += reply.usage;
        doc.kind = parse_kind(&reply.json);
    }
    let mut records = vec![];
    for doc in &docs {
        let (recs, u) = extract_document(doc, backend, |page, pages| {
            if cancel.load(Ordering::Relaxed) {
                return Err(ModelError::Cancelled);
            }
            on_stage(Stage::Extracting {
                name: doc.name.clone(),
                page,
                pages,
            });
            Ok(())
        })?;
        usage += u;
        records.extend(recs);
    }
    check(cancel)?;
    on_stage(Stage::Checking);
    let mut case = Case {
        documents: docs,
        records,
        findings: vec![],
    };
    verify_case(&mut case);
    case.findings = run_checks(&case);
    Ok(Investigation {
        case,
        usage,
        backend: backend.name(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::{ModelReply, ModelRequest};
    use crate::model::{DocKind, Page, Verification};
    use serde_json::{Value, json};
    use std::sync::Mutex;

    /// Answers classification by keyword and extraction from a fixed script.
    struct Scripted {
        pages: Mutex<Vec<Value>>,
    }

    impl ModelBackend for Scripted {
        fn name(&self) -> String {
            "scripted".into()
        }
        fn complete_json(&self, req: &ModelRequest) -> Result<ModelReply, ModelError> {
            let json = if req.task == "classify" {
                let kind = if req.prompt.contains("EXPLANATION OF BENEFITS") {
                    "eob"
                } else if req.prompt.contains("STATEMENT") {
                    "bill"
                } else {
                    "other"
                };
                json!({ "kind": kind })
            } else {
                self.pages.lock().unwrap().remove(0)
            };
            Ok(ModelReply {
                json,
                usage: Usage {
                    input_tokens: 10,
                    output_tokens: 2,
                    calls: 1,
                },
            })
        }
    }

    const ROW1: &str = "10/13/2026  85025  Blood count  1  $48.00";
    const ROW2: &str = "10/13/2026  85025  Blood count  1  $48.00";

    fn bill() -> Document {
        Document {
            id: "doc1".into(),
            name: "bill.txt".into(),
            kind: DocKind::Unrecognized,
            pages: vec![
                Page {
                    number: 1,
                    text: format!("CLINIC STATEMENT\n{ROW1}\n{ROW2}"),
                },
                Page {
                    number: 2,
                    text: "Total charges $96.00  Balance due $96.00".into(),
                },
            ],
        }
    }

    fn line(text: &str) -> Value {
        json!({"source_text": text, "date": "10/13/2026", "code": "85025", "modifiers": [],
               "units": 1, "charge": "$48.00"})
    }

    #[test]
    fn end_to_end_with_scripted_model() {
        let backend = Scripted {
            pages: Mutex::new(vec![
                json!({"lines": [line(ROW1), line(ROW2)], "header": null, "is_itemized": true}),
                json!({"lines": [], "header": {"source_text": "Total charges $96.00  Balance due $96.00",
                        "total_charges": "$96.00", "balance_due": "$96.00"}, "is_itemized": true}),
            ]),
        };
        let other = Document {
            id: "doc2".into(),
            name: "letter.txt".into(),
            kind: DocKind::Unrecognized,
            pages: vec![Page {
                number: 1,
                text: "Dear patient, hello".into(),
            }],
        };
        let mut stages = vec![];
        let inv = investigate_documents(
            vec![bill(), other],
            &backend,
            &mut |s| stages.push(s),
            &AtomicBool::new(false),
        )
        .unwrap();
        assert_eq!(inv.case.documents[0].kind, DocKind::Bill);
        assert_eq!(inv.case.documents[1].kind, DocKind::Unrecognized);
        assert_eq!(inv.case.records.len(), 3);
        assert!(
            inv.case
                .records
                .iter()
                .all(|r| r.verification == Verification::Verified)
        );
        let rules: Vec<&str> = inv.case.findings.iter().map(|f| f.rule.as_str()).collect();
        assert_eq!(rules, vec!["duplicate_charge"]);
        assert_eq!(inv.usage.calls, 4, "2 classify + 2 pages");
        assert_eq!(inv.backend, "scripted");
        assert!(stages.contains(&Stage::Extracting {
            name: "bill.txt".into(),
            page: 2,
            pages: 2
        }));
        assert_eq!(stages.last(), Some(&Stage::Checking));
    }

    #[test]
    fn cancellation_stops_before_model_calls() {
        let backend = Scripted {
            pages: Mutex::new(vec![]),
        };
        let err =
            investigate_documents(vec![bill()], &backend, &mut |_| {}, &AtomicBool::new(true))
                .unwrap_err();
        assert!(matches!(err, PipelineError::Cancelled));
    }

    #[test]
    fn no_documents_is_an_error() {
        let backend = Scripted {
            pages: Mutex::new(vec![]),
        };
        let err = investigate_documents(vec![], &backend, &mut |_| {}, &AtomicBool::new(false))
            .unwrap_err();
        assert!(matches!(err, PipelineError::NoDocuments));
    }

    #[test]
    fn stage_messages_read_well() {
        let s = Stage::Extracting {
            name: "b.pdf".into(),
            page: 1,
            pages: 3,
        };
        assert_eq!(s.to_string(), "Reading line items in b.pdf (page 1 of 3)…");
    }
}
