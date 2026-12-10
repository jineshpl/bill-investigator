//! Prompts, output schemas and the mapping from model output to records.
//!
//! Extraction runs one page at a time: the page number comes from us, not the
//! model, and each request fits a small local model's context window.

use serde::Deserialize;
use serde_json::{Value, json};

use crate::backend::{ModelBackend, ModelError, ModelRequest, Usage};
use crate::dates::{dates_in, parse_date};
use crate::model::{
    DocKind, Document, HeaderData, LineData, Record, RecordData, RecordKind, SourceRef,
};
use crate::money::{amount_field, money_tokens};

const CLASSIFY_SYSTEM: &str = "You sort documents. Answer only with JSON that matches the schema.";

/// How much of a document the classifier sees.
const CLASSIFY_CHARS: usize = 4000;

pub fn classify_request(doc: &Document) -> ModelRequest {
    let text: String = doc.joined_text().chars().take(CLASSIFY_CHARS).collect();
    ModelRequest {
        task: "classify".into(),
        system: CLASSIFY_SYSTEM.into(),
        prompt: format!(
            "Is this document a medical bill or statement from a provider (\"bill\"), an \
             explanation of benefits from an insurer (\"eob\"), or something else (\"other\")?\n\n\
             <document>\n{text}\n</document>"
        ),
        schema: json!({
            "type": "object",
            "properties": {"kind": {"type": "string", "enum": ["bill", "eob", "other"]}},
            "required": ["kind"]
        }),
    }
}

/// Interpret the classifier's answer, tolerating case and stray whitespace.
pub fn parse_kind(reply: &Value) -> DocKind {
    match reply
        .get("kind")
        .and_then(Value::as_str)
        .map(|s| s.trim().to_ascii_lowercase())
        .as_deref()
    {
        Some("bill") => DocKind::Bill,
        Some("eob") => DocKind::Eob,
        _ => DocKind::Unrecognized,
    }
}

const EXTRACT_SYSTEM: &str = "You copy facts out of medical billing documents exactly as printed. \
Never guess, compute or fill in values that are not printed. Answer only with JSON that matches the schema.";

const RULES: &str = "Rules:\n\
- One entry in \"lines\" per printed service row. Skip subtotal, total and payment rows.\n\
- \"source_text\": copy the whole printed row exactly as it appears, character for character.\n\
- Amounts: copy as printed, including $ and parentheses, e.g. \"$1,234.00\" or \"(45.00)\". A printed $0.00 is a value, not empty.\n\
- \"date\": the service date as printed. \"code\": the CPT/HCPCS code without modifiers. \"modifiers\": only two-character suffixes printed joined to the code with a hyphen; most rows have none, so use [].\n\
- \"units\": the printed unit count, or null if no units column.\n\
- Use null for anything not printed on this page.\n\
- \"totals\": if this page prints a totals block (e.g. Total charges, Adjustments, Payments, Balance due, or Claim totals), copy that whole block into \"source_text\" and fill in its amounts. If the page has no totals block, set \"source_text\" to \"\" and the amounts to null.";

fn string_or_null() -> Value {
    json!({"type": ["string", "null"]})
}

fn line_schema(kind: DocKind) -> Value {
    let mut props = json!({
        "source_text": {"type": "string"},
        "date": string_or_null(),
        "code": string_or_null(),
        "modifiers": {"type": "array", "items": {"type": "string"}},
        "description": string_or_null(),
        "units": {"type": ["integer", "null"]},
        "charge": string_or_null(),
    });
    let extra: &[&str] = match kind {
        DocKind::Eob => &["allowed", "plan_paid", "patient_responsibility"],
        _ => &["balance"],
    };
    for k in extra {
        props[*k] = string_or_null();
    }
    json!({"type": "object", "properties": props, "required": ["source_text", "code", "charge"]})
}

fn header_schema(kind: DocKind) -> Value {
    let keys: &[&str] = match kind {
        DocKind::Eob => &[
            "account_or_claim",
            "total_charges",
            "plan_paid",
            "patient_responsibility",
        ],
        _ => &[
            "account_or_claim",
            "total_charges",
            "adjustments",
            "payments",
            "balance_due",
        ],
    };
    let mut props = json!({"source_text": {"type": "string"}});
    for k in keys {
        props[*k] = string_or_null();
    }
    let required: Vec<&str> = std::iter::once("source_text")
        .chain(keys.iter().copied())
        .collect();
    // Required, not nullable: small models fill required fields far more
    // reliably than they choose to fill an optional object.
    json!({"type": "object", "properties": props, "required": required})
}

pub fn extract_request(doc: &Document, page: u32) -> ModelRequest {
    extract_request_with_hint(doc, page, None)
}

/// Lines on a page that look like service rows: they start with a date and
/// print a money amount, and aren't payments, adjustments or totals.
pub fn printed_rows(text: &str) -> usize {
    text.lines()
        .filter(|l| {
            let t = l.trim_start();
            let lower = t.to_ascii_lowercase();
            // A row starts with a date or a billing code, or prints a date
            // somewhere, and prints an amount.
            let first = t.split_whitespace().next().unwrap_or_default();
            let code_first = first.len() == 5
                && first.chars().all(|c| c.is_ascii_alphanumeric())
                && first.chars().filter(|c| c.is_ascii_digit()).count() >= 4;
            (parse_date(first).is_some() || code_first || !dates_in(t).is_empty())
                && !money_tokens(t).is_empty()
                && !["payment", "adjustment", "total", "balance forward"]
                    .iter()
                    .any(|w| lower.contains(w))
        })
        .count()
}

/// [`extract_request`], optionally telling the model what its last answer missed.
pub fn extract_request_with_hint(doc: &Document, page: u32, hint: Option<&str>) -> ModelRequest {
    let kind = doc.kind;
    let what = match kind {
        DocKind::Eob => {
            "an insurer's explanation of benefits (EOB). Charge is the billed amount for the row."
        }
        _ => "a provider's medical bill. Balance is the per-row balance if the bill prints one.",
    };
    let text = doc.page(page).map(|p| p.text.as_str()).unwrap_or_default();
    let mut schema = json!({
        "type": "object",
        "properties": {
            "lines": {"type": "array", "items": line_schema(kind)},
            "totals": header_schema(kind),
        },
        "required": ["lines", "totals"]
    });
    if kind == DocKind::Bill {
        schema["properties"]["is_itemized"] = json!({"type": "boolean"});
        schema["required"] = json!(["lines", "totals", "is_itemized"]);
    }
    ModelRequest {
        task: format!(
            "extract_{}",
            if kind == DocKind::Eob { "eob" } else { "bill" }
        ),
        system: EXTRACT_SYSTEM.into(),
        prompt: format!(
            "This is page {page} of {}. {RULES}{}{}\n\n<page>\n{text}\n</page>",
            what,
            if kind == DocKind::Bill {
                "\n- \"is_itemized\": true if the bill lists individual services with codes or amounts, false if it only shows totals."
            } else {
                ""
            },
            hint.unwrap_or_default()
        ),
        schema,
    }
}

#[derive(Debug, Deserialize, Default)]
struct PageOut {
    #[serde(default)]
    lines: Vec<LineOut>,
    #[serde(default, alias = "totals")]
    header: Option<HeaderOut>,
    #[serde(default)]
    is_itemized: Option<bool>,
}

#[derive(Debug, Deserialize)]
struct LineOut {
    #[serde(default)]
    source_text: String,
    #[serde(default)]
    date: Option<String>,
    #[serde(default, deserialize_with = "lenient_string")]
    code: Option<String>,
    #[serde(default, deserialize_with = "lenient_list")]
    modifiers: Vec<String>,
    #[serde(default)]
    description: Option<String>,
    #[serde(default, deserialize_with = "lenient_number")]
    units: Option<f64>,
    #[serde(default, deserialize_with = "lenient_string")]
    charge: Option<String>,
    #[serde(default, deserialize_with = "lenient_string")]
    balance: Option<String>,
    #[serde(default, deserialize_with = "lenient_string")]
    allowed: Option<String>,
    #[serde(default, deserialize_with = "lenient_string")]
    plan_paid: Option<String>,
    #[serde(default, deserialize_with = "lenient_string")]
    patient_responsibility: Option<String>,
}

#[derive(Debug, Deserialize)]
struct HeaderOut {
    #[serde(default)]
    source_text: String,
    #[serde(default, deserialize_with = "lenient_string")]
    account_or_claim: Option<String>,
    #[serde(default, deserialize_with = "lenient_string")]
    total_charges: Option<String>,
    #[serde(default, deserialize_with = "lenient_string")]
    adjustments: Option<String>,
    #[serde(default, deserialize_with = "lenient_string")]
    payments: Option<String>,
    #[serde(default, deserialize_with = "lenient_string")]
    balance_due: Option<String>,
    #[serde(default, deserialize_with = "lenient_string")]
    plan_paid: Option<String>,
    #[serde(default, deserialize_with = "lenient_string")]
    patient_responsibility: Option<String>,
}

/// Small models sometimes answer `48.0` for `"$48.00"` or `""` for null.
fn lenient_string<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    Ok(match Option::<Value>::deserialize(d)? {
        Some(Value::String(s)) if !s.trim().is_empty() => Some(s.trim().to_string()),
        Some(Value::Number(n)) => Some(n.to_string()),
        _ => None,
    })
}

/// `["RT"]`, `"RT"`, `"RT, 59"` or null.
fn lenient_list<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Vec<String>, D::Error> {
    Ok(match Option::<Value>::deserialize(d)? {
        Some(Value::Array(items)) => items
            .into_iter()
            .filter_map(|v| match v {
                Value::String(s) => Some(s),
                Value::Number(n) => Some(n.to_string()),
                _ => None,
            })
            .collect(),
        Some(Value::String(s)) => s.split([',', ' ', '-']).map(str::to_string).collect(),
        _ => vec![],
    })
}

/// `1`, `1.0` or `"1"`.
fn lenient_number<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<f64>, D::Error> {
    Ok(match Option::<Value>::deserialize(d)? {
        Some(Value::Number(n)) => n.as_f64(),
        Some(Value::String(s)) => s.trim().parse().ok(),
        _ => None,
    })
}

fn clean(s: Option<String>) -> Option<String> {
    s.map(|s| s.trim().to_string()).filter(|s| !s.is_empty())
}

/// What one page yielded.
#[derive(Debug, Default)]
pub struct PageRecords {
    pub lines: Vec<(SourceRef, LineData)>,
    pub header: Option<(SourceRef, HeaderData)>,
}

/// Turn a page reply into records' parts. Malformed entries are dropped.
pub fn parse_page(doc: &Document, page: u32, reply: &Value) -> Result<PageRecords, ModelError> {
    let out: PageOut =
        serde_json::from_value(reply.clone()).map_err(|e| ModelError::BadOutput {
            task: format!("extract page {page}"),
            reason: e.to_string(),
        })?;
    let src = |text: String| SourceRef {
        doc_id: doc.id.clone(),
        page,
        source_text: text,
    };
    let mut rec = PageRecords::default();
    for l in out.lines {
        if l.source_text.trim().is_empty() {
            continue;
        }
        let units = l
            .units
            .filter(|u| *u >= 0.0 && u.fract() == 0.0 && *u <= 10_000.0)
            .map(|u| u as u32);
        rec.lines.push((
            src(l.source_text),
            LineData {
                date: clean(l.date),
                code: clean(l.code),
                modifiers: l
                    .modifiers
                    .into_iter()
                    .filter_map(|m| clean(Some(m)))
                    .collect(),
                description: clean(l.description),
                units,
                charge: l.charge.as_deref().map(amount_field),
                balance: l.balance.as_deref().map(amount_field),
                allowed: l.allowed.as_deref().map(amount_field),
                plan_paid: l.plan_paid.as_deref().map(amount_field),
                patient_responsibility: l.patient_responsibility.as_deref().map(amount_field),
            },
        ));
    }
    if let Some(h) = out.header.filter(|h| !h.source_text.trim().is_empty()) {
        let is_itemized = match doc.kind {
            DocKind::Bill => Some(out.is_itemized.unwrap_or(true) || !rec.lines.is_empty()),
            _ => None,
        };
        // An account or claim number is short and prints no amounts; anything
        // else is the model putting the wrong text in the field.
        let account = h
            .account_or_claim
            .filter(|a| a.chars().count() <= 40 && money_tokens(a).is_empty());
        rec.header = Some((
            src(h.source_text),
            HeaderData {
                account_or_claim: account,
                total_charges: h.total_charges.as_deref().map(amount_field),
                adjustments: h.adjustments.as_deref().map(amount_field),
                payments: h.payments.as_deref().map(amount_field),
                balance_due: h.balance_due.as_deref().map(amount_field),
                is_itemized,
                plan_paid: h.plan_paid.as_deref().map(amount_field),
                patient_responsibility: h.patient_responsibility.as_deref().map(amount_field),
            },
        ));
    }
    Ok(rec)
}

/// Extract every page of a bill or EOB into records. A page whose reply
/// can't be used is skipped and listed in the returned unread pages; any
/// other model error stops the extraction.
pub fn extract_document(
    doc: &Document,
    backend: &dyn ModelBackend,
    mut on_page: impl FnMut(u32, u32) -> Result<(), ModelError>,
) -> Result<Extracted, ModelError> {
    let (line_kind, header_kind) = match doc.kind {
        DocKind::Bill => (RecordKind::BillLine, RecordKind::BillHeader),
        DocKind::Eob => (RecordKind::EobLine, RecordKind::EobHeader),
        DocKind::Unrecognized => return Ok(Extracted::default()),
    };
    let total = doc.pages.len() as u32;
    let mut out = Extracted::default();
    let (mut n_lines, mut n_headers) = (0, 0);
    for page in &doc.pages {
        on_page(page.number, total)?;
        if page.text.trim().is_empty() {
            continue;
        }
        let mut ask = |hint: Option<&str>| match backend.complete_json(&extract_request_with_hint(
            doc,
            page.number,
            hint,
        )) {
            Ok(reply) => {
                out.usage += reply.usage;
                parse_page(doc, page.number, &reply.json)
            }
            Err(e) => Err(e),
        };
        let mut parsed = ask(None);
        // Small models sometimes drop rows, often the last one. Ask once more,
        // and if rows are still missing, mark the page as not fully read so the
        // checks that need every row stay silent rather than guess.
        let printed = printed_rows(&page.text);
        if let Ok(p) = &parsed
            && p.lines.len() < printed
        {
            let hint = format!(
                "\n- This page prints {printed} service rows, but your previous answer listed {}. List every service row.",
                p.lines.len()
            );
            if let Ok(again) = ask(Some(&hint))
                && again.lines.len() > parsed.as_ref().map_or(0, |p| p.lines.len())
            {
                parsed = Ok(again);
            }
        }
        if parsed.as_ref().is_ok_and(|p| p.lines.len() < printed) {
            out.unread_pages.push(page.number);
        }
        let parsed = match parsed {
            Ok(p) => p,
            Err(ModelError::BadOutput { .. }) => {
                out.unread_pages.push(page.number);
                continue;
            }
            Err(e) => return Err(e),
        };
        for (src, data) in parsed.lines {
            out.records
                .push(Record::new(line_kind, n_lines, src, RecordData::Line(data)));
            n_lines += 1;
        }
        if let Some((src, data)) = parsed.header {
            out.records.push(Record::new(
                header_kind,
                n_headers,
                src,
                RecordData::Header(data),
            ));
            n_headers += 1;
        }
    }
    Ok(out)
}

/// What [`extract_document`] produced.
#[derive(Debug, Default)]
pub struct Extracted {
    pub records: Vec<Record>,
    pub usage: Usage,
    pub unread_pages: Vec<u32>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Page;

    fn doc(kind: DocKind) -> Document {
        Document {
            unread_pages: vec![],
            id: "d".into(),
            name: "d.txt".into(),
            kind,
            pages: vec![Page {
                number: 1,
                text: "10/13/2026 85025 CBC 1 $48.00".into(),
            }],
        }
    }

    #[test]
    fn classifier_answers_are_lenient() {
        assert_eq!(parse_kind(&json!({"kind": " Bill "})), DocKind::Bill);
        assert_eq!(parse_kind(&json!({"kind": "EOB"})), DocKind::Eob);
        assert_eq!(
            parse_kind(&json!({"kind": "letter"})),
            DocKind::Unrecognized
        );
        assert_eq!(parse_kind(&json!({})), DocKind::Unrecognized);
    }

    #[test]
    fn requests_carry_page_text_and_kind_specific_schema() {
        let bill = extract_request(&doc(DocKind::Bill), 1);
        assert!(bill.prompt.contains("10/13/2026 85025 CBC 1 $48.00"));
        assert_eq!(bill.task, "extract_bill");
        assert!(bill.schema["properties"]["is_itemized"].is_object());
        assert_eq!(
            bill.schema["properties"]["totals"]["type"], "object",
            "totals is never null"
        );
        assert!(
            bill.schema["required"]
                .as_array()
                .unwrap()
                .contains(&json!("totals"))
        );
        assert!(bill.schema["properties"]["lines"]["items"]["properties"]["balance"].is_object());
        let eob = extract_request(&doc(DocKind::Eob), 1);
        assert_eq!(eob.task, "extract_eob");
        assert!(eob.schema["properties"]["lines"]["items"]["properties"]["allowed"].is_object());
        assert!(eob.schema["properties"].get("is_itemized").is_none());
    }

    #[test]
    fn page_output_maps_to_records_leniently() {
        let reply = json!({
            "lines": [
                {"source_text": "10/13/2026 85025 CBC 1 $48.00", "date": "10/13/2026", "code": "85025",
                 "modifiers": null, "units": 1.0, "charge": 48.0},
                {"source_text": "  ", "code": "x"},
                {"source_text": "row", "code": "", "units": 1.5, "charge": ""}
            ],
            "header": {"source_text": "Total $48.00", "total_charges": "$48.00"},
            "is_itemized": false
        });
        let p = parse_page(&doc(DocKind::Bill), 1, &reply).unwrap();
        assert_eq!(p.lines.len(), 2, "blank source_text dropped");
        let none = json!({"lines": [], "totals": {"source_text": "", "total_charges": null}});
        assert!(
            parse_page(&doc(DocKind::Bill), 1, &none)
                .unwrap()
                .header
                .is_none(),
            "empty totals = none"
        );
        let named = json!({"lines": [], "totals": {"source_text": "Total $5.00", "total_charges": "$5.00",
            "account_or_claim": "Total charges $5.00  Balance due $5.00"}});
        let h = parse_page(&doc(DocKind::Bill), 1, &named)
            .unwrap()
            .header
            .unwrap()
            .1;
        assert_eq!(
            h.account_or_claim, None,
            "a totals line is not an account number"
        );
        let ok = json!({"lines": [], "totals": {"source_text": "Total $5.00", "account_or_claim": "SAMPLE-2002"}});
        let h = parse_page(&doc(DocKind::Bill), 1, &ok)
            .unwrap()
            .header
            .unwrap()
            .1;
        assert_eq!(h.account_or_claim.as_deref(), Some("SAMPLE-2002"));
        let (src, l) = &p.lines[0];
        assert_eq!(src.page, 1);
        assert_eq!(l.units, Some(1));
        assert_eq!(l.charge.as_deref(), Some("48.0"));
        assert!(l.modifiers.is_empty());
        let (_, l2) = &p.lines[1];
        assert_eq!(
            (l2.code.as_deref(), l2.units, l2.charge.as_deref()),
            (None, None, None)
        );
        let (_, h) = p.header.unwrap();
        assert_eq!(
            h.is_itemized,
            Some(true),
            "lines on the page mean it is itemized"
        );
    }

    #[test]
    fn units_and_modifiers_tolerate_common_shapes() {
        let reply = json!({"lines": [
            {"source_text": "a", "code": "73560", "units": "2", "modifiers": "RT", "charge": "$1.00"},
            {"source_text": "b", "code": "73560", "units": "two", "modifiers": ["LT", 59], "charge": "$1.00"}
        ], "header": null});
        let p = parse_page(&doc(DocKind::Bill), 1, &reply).unwrap();
        assert_eq!(p.lines[0].1.units, Some(2));
        assert_eq!(p.lines[0].1.modifiers, vec!["RT"]);
        assert_eq!(p.lines[1].1.units, None);
        assert_eq!(p.lines[1].1.modifiers, vec!["LT", "59"]);
    }

    #[test]
    fn printed_rows_counts_service_rows_only() {
        let page = "Statement date: 12/01/2026\nDate  Code  Charge\n10/13/2026  85025  CBC  1  $48.00\n\
                    10/13/2026  36415  Draw  1  $15.00\n10/20/2026  Payment - thank you  ($50.00)\n\
                    Total charges $63.00";
        assert_eq!(printed_rows(page), 2);
        let modern = "Account number SAMPLE-1     Statement date Dec 1, 2026\n\
                      Service  Date of service  Description  Qty  Amount\n\
                      85025    Oct 13, 2026     CBC          1    48.00\n\
                      85025    Oct 13, 2026     CBC          1    48.00\n\
                      Total charges: 96.00   Amount due: 96.00";
        assert_eq!(printed_rows(modern), 2);
        let eob = "Claim C1   Service date: Oct 13, 2026\nJ1100   Dexamethasone   10.00   6.00   4.80   1.20";
        assert_eq!(printed_rows(eob), 1, "code-first row without a date");
    }

    #[test]
    fn missing_rows_trigger_one_retry_then_mark_the_page() {
        use crate::backend::ModelReply;
        use std::sync::Mutex;
        struct Forgetful(Mutex<Vec<String>>, bool);
        impl ModelBackend for Forgetful {
            fn name(&self) -> String {
                "f".into()
            }
            fn complete_json(&self, req: &ModelRequest) -> Result<ModelReply, ModelError> {
                self.0.lock().unwrap().push(req.prompt.clone());
                let retry = req.prompt.contains("your previous answer listed");
                let row = |t: &str| json!({"source_text": t, "code": t.split_whitespace().nth(1), "charge": "$1.00"});
                let lines = if retry && self.1 {
                    vec![
                        row("10/13/2026 11111 a 1 $1.00"),
                        row("10/13/2026 22222 b 1 $1.00"),
                    ]
                } else {
                    vec![row("10/13/2026 11111 a 1 $1.00")]
                };
                Ok(ModelReply {
                    json: json!({"lines": lines, "totals": {"source_text": ""}}),
                    usage: Usage::default(),
                })
            }
        }
        let mut d = doc(DocKind::Bill);
        d.pages[0].text = "10/13/2026 11111 a 1 $1.00\n10/13/2026 22222 b 1 $1.00".into();
        let fixed = Forgetful(Mutex::new(vec![]), true);
        let out = extract_document(&d, &fixed, |_, _| Ok(())).unwrap();
        assert_eq!(out.records.len(), 2, "retry recovered the row");
        assert!(out.unread_pages.is_empty());
        assert!(
            fixed.0.lock().unwrap()[1]
                .contains("prints 2 service rows, but your previous answer listed 1")
        );
        let stubborn = Forgetful(Mutex::new(vec![]), false);
        let out = extract_document(&d, &stubborn, |_, _| Ok(())).unwrap();
        assert_eq!(out.records.len(), 1);
        assert_eq!(
            out.unread_pages,
            vec![1],
            "still missing a row: not fully read"
        );
        assert_eq!(stubborn.0.lock().unwrap().len(), 2, "exactly one retry");
    }

    #[test]
    fn wrong_shape_is_bad_output() {
        let err = parse_page(&doc(DocKind::Bill), 1, &json!({"lines": "nope"})).unwrap_err();
        assert!(matches!(err, ModelError::BadOutput { .. }));
    }
}
