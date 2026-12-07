//! A draft letter to the provider's billing office, built only from the
//! verified findings and the text they quote. Placeholders in [brackets] are
//! left for the person to fill in.

use std::fmt::Write;

use crate::model::{Case, DocKind, Finding, RecordKind};

/// Sentences in finding explanations that address the reader, not the provider.
const READER_ADVICE: &[&str] = &[
    "It may be worth asking",
    "An itemized bill can be requested",
];

/// The explanation without advice aimed at the reader.
fn facts(f: &Finding) -> String {
    f.explanation
        .split_inclusive(". ")
        .filter(|s| !READER_ADVICE.iter().any(|a| s.trim_start().starts_with(a)))
        .collect::<String>()
        .trim()
        .to_string()
}

fn account(case: &Case) -> Option<String> {
    case.verified()
        .filter(|r| r.kind == RecordKind::BillHeader)
        .find_map(|r| r.header()?.account_or_claim.clone())
}

/// Draft a letter asking the provider to review each finding. `None` if there
/// is nothing to ask about.
pub fn draft_letter(case: &Case) -> Option<String> {
    if case.findings.is_empty() {
        return None;
    }
    let mut s = String::new();
    let _ = writeln!(s, "[Your name]\n[Your address]\n[Date]\n");
    let _ = writeln!(s, "Billing Office\n[Provider name and address]\n");
    let account = account(case).unwrap_or_else(|| "[account number]".into());
    let _ = writeln!(s, "Re: Request for billing review, account {account}\n");
    let _ = writeln!(
        s,
        "Hello,\n\nI am reviewing my statement and have some questions. Could you please look into \
         the items below and send me an itemized bill and a corrected statement if anything needs \
         to change?\n"
    );
    for (i, f) in case.findings.iter().enumerate() {
        let _ = writeln!(s, "{}. {}. {}", i + 1, f.title, facts(f));
        for id in &f.evidence {
            if let Some(r) = case.record(id) {
                let doc = case.document(r.doc_id());
                let what = match doc.map(|d| d.kind) {
                    Some(DocKind::Eob) => "The explanation of benefits shows",
                    _ => "The statement shows",
                };
                let _ = writeln!(s, "   {what}: \"{}\"", r.source.source_text.trim());
            }
        }
        s.push('\n');
    }
    if case.documents.iter().any(|d| d.kind == DocKind::Eob) {
        let _ = writeln!(
            s,
            "I have enclosed a copy of the explanation of benefits from my insurer.\n"
        );
    }
    let _ = writeln!(
        s,
        "Please keep this account out of collections while these questions are reviewed, and \
         reply in writing.\n\nThank you,\n\n[Your name]\n[Phone or email]"
    );
    Some(s)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::checks::run_checks;
    use crate::checks::testkit::*;
    use crate::model::HeaderData;

    #[test]
    fn letter_lists_each_finding_with_its_quoted_evidence() {
        let mut case = bill_case(
            &[
                row("10/13/2026", "85025", 1, "$48.00"),
                row("10/13/2026", "85025", 1, "$48.00"),
            ],
            Some(HeaderData {
                total_charges: Some("$96.00".into()),
                balance_due: Some("$96.00".into()),
                is_itemized: Some(true),
                ..Default::default()
            }),
        );
        case.findings = run_checks(&case);
        let letter = draft_letter(&case).unwrap();
        assert!(
            letter.contains("1. Charge for 85025 appears 2 times. This charge appears 2 times")
        );
        assert!(letter.contains("The statement shows: \"10/13/2026  85025  Service  1  $48.00\""));
        assert!(letter.contains("[account number]"));
        assert!(
            !letter.contains("It may be worth asking"),
            "reader advice is dropped"
        );
        assert!(!letter.contains("enclosed a copy of the explanation"));
    }

    #[test]
    fn no_findings_no_letter() {
        let case = bill_case(&[row("10/13/2026", "85025", 1, "$48.00")], None);
        assert!(draft_letter(&case).is_none());
    }
}
