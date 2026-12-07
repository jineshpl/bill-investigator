//! Domain model: documents, extracted records, findings and the case that ties them together.

use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};

use crate::money::parse_money;

/// One page of text from an uploaded document. Pages are numbered from 1.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Page {
    pub number: u32,
    pub text: String,
}

/// What a document is, as decided by the classifier.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DocKind {
    /// A provider's bill or statement.
    Bill,
    /// An insurer's explanation of benefits.
    Eob,
    /// Anything else. Nothing is extracted from it.
    Unrecognized,
}

impl DocKind {
    pub fn label(self) -> &'static str {
        match self {
            DocKind::Bill => "Medical bill",
            DocKind::Eob => "Explanation of benefits",
            DocKind::Unrecognized => "Not recognized",
        }
    }
}

/// A document the user loaded.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Document {
    pub id: String,
    pub name: String,
    pub kind: DocKind,
    pub pages: Vec<Page>,
    /// Pages the model could not read. Results for this document may be incomplete.
    #[serde(default)]
    pub unread_pages: Vec<u32>,
}

impl Document {
    pub fn page(&self, number: u32) -> Option<&Page> {
        self.pages.iter().find(|p| p.number == number)
    }

    /// All page text, pages separated by a blank line.
    pub fn joined_text(&self) -> String {
        self.pages
            .iter()
            .map(|p| p.text.as_str())
            .collect::<Vec<_>>()
            .join("\n\n")
    }
}

/// Where a record came from: the page and the verbatim text the model quoted.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SourceRef {
    pub doc_id: String,
    pub page: u32,
    pub source_text: String,
}

/// One service line, on a bill or an EOB. Amounts stay as printed so the
/// verifier can compare them to the page.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct LineData {
    pub date: Option<String>,
    pub code: Option<String>,
    #[serde(default)]
    pub modifiers: Vec<String>,
    pub description: Option<String>,
    pub units: Option<u32>,
    /// Billed amount.
    pub charge: Option<String>,
    /// Bill only: what the bill says is still owed for this line.
    pub balance: Option<String>,
    /// EOB only.
    pub allowed: Option<String>,
    /// EOB only.
    pub plan_paid: Option<String>,
    /// EOB only.
    pub patient_responsibility: Option<String>,
}

impl LineData {
    pub fn charge_value(&self) -> Option<Decimal> {
        self.charge.as_deref().and_then(parse_money)
    }
    pub fn allowed_value(&self) -> Option<Decimal> {
        self.allowed.as_deref().and_then(parse_money)
    }
    pub fn plan_paid_value(&self) -> Option<Decimal> {
        self.plan_paid.as_deref().and_then(parse_money)
    }
    pub fn balance_value(&self) -> Option<Decimal> {
        self.balance.as_deref().and_then(parse_money)
    }
    pub fn patient_responsibility_value(&self) -> Option<Decimal> {
        self.patient_responsibility.as_deref().and_then(parse_money)
    }

    /// Printed amounts this line claims, for the verifier.
    pub fn printed_amounts(&self) -> Vec<&str> {
        [
            &self.charge,
            &self.balance,
            &self.allowed,
            &self.plan_paid,
            &self.patient_responsibility,
        ]
        .into_iter()
        .filter_map(|a| a.as_deref())
        .collect()
    }
}

/// The totals block of a bill or an EOB.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct HeaderData {
    pub account_or_claim: Option<String>,
    pub total_charges: Option<String>,
    pub adjustments: Option<String>,
    pub payments: Option<String>,
    pub balance_due: Option<String>,
    /// Bill only: whether the bill lists individual services.
    pub is_itemized: Option<bool>,
    /// EOB only.
    pub plan_paid: Option<String>,
    /// EOB only.
    pub patient_responsibility: Option<String>,
}

impl HeaderData {
    pub fn printed_amounts(&self) -> Vec<&str> {
        [
            &self.total_charges,
            &self.adjustments,
            &self.payments,
            &self.balance_due,
            &self.plan_paid,
            &self.patient_responsibility,
        ]
        .into_iter()
        .filter_map(|a| a.as_deref())
        .collect()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RecordKind {
    BillHeader,
    BillLine,
    EobHeader,
    EobLine,
}

impl RecordKind {
    pub fn is_line(self) -> bool {
        matches!(self, RecordKind::BillLine | RecordKind::EobLine)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum RecordData {
    Line(LineData),
    Header(HeaderData),
}

/// Whether a record was found on the page it cites.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "status", content = "reason", rename_all = "snake_case")]
pub enum Verification {
    Pending,
    Verified,
    Unverified(String),
}

/// One fact extracted from a document, with the text that supports it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Record {
    /// `{doc_id}:{kind}:{index}`
    pub id: String,
    pub kind: RecordKind,
    pub source: SourceRef,
    pub data: RecordData,
    pub verification: Verification,
}

impl Record {
    pub fn new(kind: RecordKind, index: usize, source: SourceRef, data: RecordData) -> Self {
        let kind_name = match kind {
            RecordKind::BillHeader => "bill_header",
            RecordKind::BillLine => "bill_line",
            RecordKind::EobHeader => "eob_header",
            RecordKind::EobLine => "eob_line",
        };
        Record {
            id: format!("{}:{kind_name}:{index}", source.doc_id),
            kind,
            source,
            data,
            verification: Verification::Pending,
        }
    }

    pub fn doc_id(&self) -> &str {
        &self.source.doc_id
    }

    pub fn is_verified(&self) -> bool {
        self.verification == Verification::Verified
    }

    pub fn line(&self) -> Option<&LineData> {
        match &self.data {
            RecordData::Line(l) => Some(l),
            RecordData::Header(_) => None,
        }
    }

    pub fn header(&self) -> Option<&HeaderData> {
        match &self.data {
            RecordData::Header(h) => Some(h),
            RecordData::Line(_) => None,
        }
    }

    pub fn printed_amounts(&self) -> Vec<&str> {
        match &self.data {
            RecordData::Line(l) => l.printed_amounts(),
            RecordData::Header(h) => h.printed_amounts(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Severity {
    Low,
    Medium,
    High,
}

impl Severity {
    pub fn label(self) -> &'static str {
        match self {
            Severity::Low => "Low",
            Severity::Medium => "Medium",
            Severity::High => "High",
        }
    }
}

/// Something worth asking the provider or insurer about.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Finding {
    pub rule: String,
    pub title: String,
    pub severity: Severity,
    pub explanation: String,
    pub dollar_impact: Option<Decimal>,
    /// Ids of the verified records this finding rests on. Never empty.
    pub evidence: Vec<String>,
}

/// Everything known about one investigation.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Case {
    pub documents: Vec<Document>,
    pub records: Vec<Record>,
    pub findings: Vec<Finding>,
}

impl Case {
    pub fn record(&self, id: &str) -> Option<&Record> {
        self.records.iter().find(|r| r.id == id)
    }

    pub fn document(&self, id: &str) -> Option<&Document> {
        self.documents.iter().find(|d| d.id == id)
    }

    pub fn verified(&self) -> impl Iterator<Item = &Record> {
        self.records.iter().filter(|r| r.is_verified())
    }

    /// Total pages, across documents, that the model could not read.
    pub fn unread_page_count(&self) -> usize {
        self.documents.iter().map(|d| d.unread_pages.len()).sum()
    }

    pub fn unverified_count(&self) -> usize {
        self.records.iter().filter(|r| !r.is_verified()).count()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rust_decimal_macros::dec;

    fn src(doc: &str) -> SourceRef {
        SourceRef {
            doc_id: doc.into(),
            page: 1,
            source_text: "x".into(),
        }
    }

    #[test]
    fn record_ids_follow_doc_kind_index() {
        let r = Record::new(
            RecordKind::BillLine,
            3,
            src("bill1"),
            RecordData::Line(LineData::default()),
        );
        assert_eq!(r.id, "bill1:bill_line:3");
        assert_eq!(r.verification, Verification::Pending);
        assert!(!r.is_verified());
        assert!(r.kind.is_line());
    }

    #[test]
    fn line_amount_accessors_parse_printed_values() {
        let l = LineData {
            charge: Some("$1,200.00".into()),
            allowed: Some("(5.00)".into()),
            ..Default::default()
        };
        assert_eq!(l.charge_value(), Some(dec!(1200.00)));
        assert_eq!(l.allowed_value(), Some(dec!(-5.00)));
        assert_eq!(l.plan_paid_value(), None);
        assert_eq!(l.printed_amounts(), vec!["$1,200.00", "(5.00)"]);
    }

    #[test]
    fn case_lookups_and_counts() {
        let mut a = Record::new(
            RecordKind::BillLine,
            0,
            src("d"),
            RecordData::Line(LineData::default()),
        );
        a.verification = Verification::Verified;
        let b = Record::new(
            RecordKind::BillHeader,
            0,
            src("d"),
            RecordData::Header(HeaderData::default()),
        );
        let case = Case {
            records: vec![a, b],
            ..Default::default()
        };
        assert!(case.record("d:bill_line:0").is_some());
        assert!(case.record("nope").is_none());
        assert_eq!(case.verified().count(), 1);
        assert_eq!(case.unverified_count(), 1);
    }

    #[test]
    fn case_round_trips_through_json() {
        let case = Case {
            documents: vec![Document {
                unread_pages: vec![],
                id: "d".into(),
                name: "bill.txt".into(),
                kind: DocKind::Bill,
                pages: vec![Page {
                    number: 1,
                    text: "hello".into(),
                }],
            }],
            records: vec![Record::new(
                RecordKind::BillLine,
                0,
                src("d"),
                RecordData::Line(LineData {
                    code: Some("99213".into()),
                    ..Default::default()
                }),
            )],
            findings: vec![Finding {
                rule: "duplicate_charge".into(),
                title: "t".into(),
                severity: Severity::High,
                explanation: "e".into(),
                dollar_impact: Some(dec!(12.50)),
                evidence: vec!["d:bill_line:0".into()],
            }],
        };
        let json = serde_json::to_string(&case).unwrap();
        let back: Case = serde_json::from_str(&json).unwrap();
        assert_eq!(back, case);
    }
}
