//! Checks turn verified records into findings.
//!
//! Every check reads only verified records, and a finding cites only the
//! records it rests on. Wording stays neutral: a finding is something that
//! may be worth asking about, never an accusation.

// mod bill_eob;
mod bill_only;

use rust_decimal::Decimal;

// pub use bill_eob::{BilledNotOnEob, BillEobAmountMismatch, PaymentNotCredited};
pub use bill_only::{DuplicateCharge, SummaryBillOnly, TotalsDontAddUp, UnitsOutlier};

use crate::model::{Case, Finding, Record, RecordKind};

/// A deterministic rule over a case.
pub trait Check: Send + Sync {
    fn id(&self) -> &'static str;
    fn run(&self, case: &Case) -> Vec<Finding>;
}

/// All deterministic checks, in report order.
pub fn all_checks() -> Vec<Box<dyn Check>> {
    vec![
        Box::new(DuplicateCharge),
        Box::new(TotalsDontAddUp),
        Box::new(UnitsOutlier),
        Box::new(SummaryBillOnly),
        // Box::new(BillEobAmountMismatch),
        // Box::new(BilledNotOnEob),
        // Box::new(PaymentNotCredited),
    ]
}

/// Run every check and order findings by severity, then dollar impact.
pub fn run_checks(case: &Case) -> Vec<Finding> {
    let mut findings: Vec<Finding> = all_checks().iter().flat_map(|c| c.run(case)).collect();
    findings.sort_by(|a, b| {
        b.severity.cmp(&a.severity).then_with(|| {
            b.dollar_impact
                .unwrap_or_default()
                .cmp(&a.dollar_impact.unwrap_or_default())
        })
    });
    findings
}

pub(crate) fn verified_of(case: &Case, kind: RecordKind) -> Vec<&Record> {
    case.records
        .iter()
        .filter(|r| r.kind == kind && r.is_verified())
        .collect()
}

pub(crate) fn all_of(case: &Case, kind: RecordKind) -> Vec<&Record> {
    case.records.iter().filter(|r| r.kind == kind).collect()
}

pub(crate) fn norm_code(code: Option<&String>) -> Option<String> {
    code.map(|c| c.trim().to_ascii_uppercase())
        .filter(|c| !c.is_empty())
}

pub(crate) const TOLERANCE: Decimal = Decimal::from_parts(1, 0, 0, false, 2);

#[cfg(test)]
pub(crate) mod testkit {
    //! Builders for check tests: a bill/EOB printed from rows, and matching records.

    use crate::model::*;
    use crate::verify::verify_case;

    pub struct Row<'a> {
        pub date: &'a str,
        pub code: &'a str,
        pub mods: &'a [&'a str],
        pub units: u32,
        pub charge: &'a str,
    }

    pub fn row<'a>(date: &'a str, code: &'a str, units: u32, charge: &'a str) -> Row<'a> {
        Row {
            date,
            code,
            mods: &[],
            units,
            charge,
        }
    }

    pub fn row_text(r: &Row) -> String {
        let code = if r.mods.is_empty() {
            r.code.to_string()
        } else {
            format!("{}-{}", r.code, r.mods.join("-"))
        };
        format!("{}  {code}  Service  {}  {}", r.date, r.units, r.charge)
    }

    pub fn line_record(doc: &str, i: usize, r: &Row) -> Record {
        Record::new(
            RecordKind::BillLine,
            i,
            SourceRef {
                doc_id: doc.into(),
                page: 1,
                source_text: row_text(r),
            },
            RecordData::Line(LineData {
                date: Some(r.date.into()),
                code: Some(r.code.into()),
                modifiers: r.mods.iter().map(|m| m.to_string()).collect(),
                description: Some("Service".into()),
                units: Some(r.units),
                charge: Some(r.charge.into()),
                ..Default::default()
            }),
        )
    }

    pub fn header_text(h: &HeaderData) -> String {
        let mut parts = vec![];
        if let Some(t) = &h.total_charges {
            parts.push(format!("Total charges {t}"));
        }
        if let Some(a) = &h.adjustments {
            parts.push(format!("Adjustments {a}"));
        }
        if let Some(p) = &h.payments {
            parts.push(format!("Payments {p}"));
        }
        if let Some(b) = &h.balance_due {
            parts.push(format!("Balance due {b}"));
        }
        parts.join("  ")
    }

    /// A bill document printing `rows` and an optional totals block, with one
    /// record per row and one header record. Records are verified.
    pub fn bill_case(rows: &[Row], header: Option<HeaderData>) -> Case {
        let mut case = Case::default();
        add_bill(&mut case, "bill", rows, header);
        verify_case(&mut case);
        case
    }

    pub fn add_bill(case: &mut Case, doc: &str, rows: &[Row], header: Option<HeaderData>) {
        let mut text = String::from("CLINIC STATEMENT\nDate  Code  Description  Units  Charge\n");
        for r in rows {
            text.push_str(&row_text(r));
            text.push('\n');
        }
        if let Some(h) = &header {
            text.push_str(&header_text(h));
            text.push('\n');
        }
        case.documents.push(Document {
            id: doc.into(),
            name: format!("{doc}.txt"),
            kind: DocKind::Bill,
            pages: vec![Page { number: 1, text }],
        });
        for (i, r) in rows.iter().enumerate() {
            case.records.push(line_record(doc, i, r));
        }
        if let Some(h) = header {
            case.records.push(Record::new(
                RecordKind::BillHeader,
                0,
                SourceRef {
                    doc_id: doc.into(),
                    page: 1,
                    source_text: header_text(&h),
                },
                RecordData::Header(h),
            ));
        }
    }

    pub fn rules(findings: &[Finding]) -> Vec<&str> {
        findings.iter().map(|f| f.rule.as_str()).collect()
    }
}
