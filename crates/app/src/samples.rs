//! Bundled synthetic samples, and a reader that understands only their fixed
//! layout so the app can be tried without a model installed.
//!
//! All names, accounts and amounts in the samples are made up.

use std::sync::LazyLock;

use bi_core::backend::{ModelBackend, ModelError, ModelReply, ModelRequest, Usage};
use bi_core::ingest::text_pages;
use bi_core::model::{DocKind, Document, Page};
use regex::Regex;
use serde_json::{Value, json};

#[derive(Debug, PartialEq)]
pub struct Sample {
    pub title: &'static str,
    pub description: &'static str,
    pub files: &'static [(&'static str, &'static str)],
}

pub static SAMPLES: [Sample; 4] = [
    Sample {
        title: "Duplicate lab charge",
        description: "A clinic statement that lists the same blood test twice.",
        files: &[(
            "duplicate-lab-bill.txt",
            include_str!("../../../samples/duplicate-lab-bill.txt"),
        )],
    },
    Sample {
        title: "Bill and EOB disagree",
        description: "A bill asking for more than the insurer's EOB says you owe, with a service the EOB never mentions.",
        files: &[
            (
                "bill-vs-eob-bill.txt",
                include_str!("../../../samples/bill-vs-eob-bill.txt"),
            ),
            (
                "bill-vs-eob-eob.txt",
                include_str!("../../../samples/bill-vs-eob-eob.txt"),
            ),
        ],
    },
    Sample {
        title: "Too many units, wrong total",
        description: "An urgent-care bill with an unusual number of injection units and a total that doesn't add up.",
        files: &[(
            "units-and-totals-bill.txt",
            include_str!("../../../samples/units-and-totals-bill.txt"),
        )],
    },
    Sample {
        title: "Clean statement",
        description: "A bill where everything adds up. Expect no questions.",
        files: &[(
            "clean-bill.txt",
            include_str!("../../../samples/clean-bill.txt"),
        )],
    },
];

impl Sample {
    pub fn documents(&self) -> Vec<Document> {
        self.files
            .iter()
            .enumerate()
            .map(|(i, (name, text))| Document {
                unread_pages: vec![],
                id: format!("doc{}", i + 1),
                name: (*name).into(),
                kind: DocKind::Unrecognized,
                pages: text_pages(text)
                    .into_iter()
                    .enumerate()
                    .map(|(n, text)| Page {
                        number: n as u32 + 1,
                        text,
                    })
                    .collect(),
            })
            .collect()
    }
}

/// Reads the bundled samples by pattern matching. Not a model: it refuses
/// any other document.
pub struct SampleReader;

const NOT_A_SAMPLE: &str = "The built-in sample reader only reads the bundled samples. \
Choose \"Local model (Ollama)\" in Settings to read your own documents";

fn is_sample(text: &str) -> bool {
    text.contains("Account: SAMPLE-") || text.contains("Claim: CLM-SAMPLE-")
}

const MONEY: &str = r"\$[\d,]+\.\d{2}";

static BILL_ROW: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(&format!(
        r"(?m)^(\d{{2}}/\d{{2}}/\d{{4}})\s+([A-Z0-9]{{5}})(?:-([A-Z0-9]{{2}}))?\s+(.+?)\s{{2,}}(\d+)\s+({MONEY})(?:\s+({MONEY}))?[ \t]*$"
    ))
    .expect("valid regex")
});
static EOB_ROW: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(&format!(
        r"(?m)^(\d{{2}}/\d{{2}}/\d{{4}})\s+([A-Z0-9]{{5}})\s+({MONEY})\s+({MONEY})\s+({MONEY})\s+({MONEY})[ \t]*$"
    ))
    .expect("valid regex")
});
static BILL_TOTALS: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?m)^Total charges (\S+)\s+Adjustments (\S+)\s+Payments (\S+)\s+Balance due (\S+)[ \t]*$",
    )
    .expect("valid regex")
});
static EOB_TOTALS: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?m)^Claim totals: Billed (\S+)\s+Plan paid (\S+)\s+Your responsibility (\S+)[ \t]*$",
    )
    .expect("valid regex")
});

fn page_text(prompt: &str) -> &str {
    let start = prompt.find("<page>\n").map_or(0, |i| i + 7);
    let end = prompt.rfind("\n</page>").unwrap_or(prompt.len());
    &prompt[start..end.max(start)]
}

fn read_bill(text: &str) -> Value {
    let lines: Vec<Value> = BILL_ROW
        .captures_iter(text)
        .map(|c| {
            json!({
                "source_text": c[0].trim(),
                "date": &c[1],
                "code": &c[2],
                "modifiers": c.get(3).map(|m| vec![m.as_str()]).unwrap_or_default(),
                "description": c[4].trim(),
                "units": c[5].parse::<u32>().ok(),
                "charge": &c[6],
                "balance": c.get(7).map(|m| m.as_str()),
            })
        })
        .collect();
    let header = BILL_TOTALS.captures(text).map(|c| {
        json!({
            "source_text": c[0].trim(),
            "total_charges": &c[1], "adjustments": &c[2], "payments": &c[3], "balance_due": &c[4],
        })
    });
    json!({"lines": lines, "header": header, "is_itemized": true})
}

fn read_eob(text: &str) -> Value {
    let lines: Vec<Value> = EOB_ROW
        .captures_iter(text)
        .map(|c| {
            json!({
                "source_text": c[0].trim(), "date": &c[1], "code": &c[2], "modifiers": [],
                "charge": &c[3], "allowed": &c[4], "plan_paid": &c[5], "patient_responsibility": &c[6],
            })
        })
        .collect();
    let header = EOB_TOTALS.captures(text).map(|c| {
        json!({
            "source_text": c[0].trim(),
            "total_charges": &c[1], "plan_paid": &c[2], "patient_responsibility": &c[3],
        })
    });
    json!({"lines": lines, "header": header})
}

impl ModelBackend for SampleReader {
    fn name(&self) -> String {
        "Built-in sample reader (no model)".into()
    }

    fn complete_json(&self, req: &ModelRequest) -> Result<ModelReply, ModelError> {
        let bad = || ModelError::Unsupported(NOT_A_SAMPLE.into());
        let json = match req.task.as_str() {
            "classify" => {
                if !is_sample(&req.prompt) {
                    return Err(bad());
                }
                let kind = if req.prompt.contains("EXPLANATION OF BENEFITS") {
                    "eob"
                } else {
                    "bill"
                };
                json!({ "kind": kind })
            }
            "extract_bill" | "extract_eob" => {
                let text = page_text(&req.prompt);
                if !is_sample(text) {
                    return Err(bad());
                }
                if req.task == "extract_eob" {
                    read_eob(text)
                } else {
                    read_bill(text)
                }
            }
            _ => return Err(bad()),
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

#[cfg(test)]
mod tests {
    use super::*;
    use bi_core::pipeline::investigate_documents;
    use std::sync::atomic::AtomicBool;

    fn rules(sample: &Sample) -> Vec<String> {
        let inv = investigate_documents(
            sample.documents(),
            &SampleReader,
            &mut |_| {},
            &AtomicBool::new(false),
        )
        .expect("sample runs");
        assert_eq!(
            inv.case.unverified_count(),
            0,
            "every sample record verifies: {:#?}",
            inv.case.records
        );
        assert!(!inv.case.records.is_empty());
        let mut r: Vec<String> = inv.case.findings.iter().map(|f| f.rule.clone()).collect();
        r.sort();
        r
    }

    #[test]
    fn duplicate_sample() {
        assert_eq!(rules(&SAMPLES[0]), vec!["duplicate_charge"]);
    }

    #[test]
    fn bill_vs_eob_sample() {
        assert_eq!(
            rules(&SAMPLES[1]),
            vec!["bill_eob_amount_mismatch", "billed_not_on_eob"]
        );
    }

    #[test]
    fn units_and_totals_sample() {
        assert_eq!(
            rules(&SAMPLES[2]),
            vec!["totals_dont_add_up", "units_outlier"]
        );
    }

    #[test]
    fn clean_sample_has_no_findings() {
        assert!(rules(&SAMPLES[3]).is_empty());
    }

    #[test]
    fn refuses_documents_that_are_not_samples() {
        let doc = Document {
            unread_pages: vec![],
            id: "doc1".into(),
            name: "real.txt".into(),
            kind: DocKind::Unrecognized,
            pages: vec![Page {
                number: 1,
                text: "Account: 12345\nTotal charges $10.00".into(),
            }],
        };
        let err = investigate_documents(
            vec![doc],
            &SampleReader,
            &mut |_| {},
            &AtomicBool::new(false),
        )
        .unwrap_err();
        assert!(
            err.to_string().contains("only reads the bundled samples"),
            "{err}"
        );
    }
}
