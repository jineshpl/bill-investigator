//! A stand-in "model" that reads documents printed in the bundled samples'
//! fixed layout by pattern matching. It lets the app be tried, and the eval
//! harness be tested, without a model. It refuses any other document.

use std::sync::LazyLock;

use regex::Regex;
use serde_json::{Value, json};

use crate::backend::{ModelBackend, ModelError, ModelReply, ModelRequest, Usage};

/// Reads the bundled samples by pattern matching. Not a model: it refuses
/// any other document.
pub struct SampleReader;

const NOT_A_SAMPLE: &str = "The built-in sample reader only reads the bundled samples. \
Choose a local model in Settings to read your own documents";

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
