//! Export an investigation as Markdown (for people) or JSON (for tools).

use std::fmt::Write;

use crate::model::{Case, Finding, Verification};
use crate::money::format_money;
use crate::pipeline::Investigation;

pub const DISCLAIMER: &str = "This report lists questions that may be worth asking your provider \
or insurer. It is not legal, medical or financial advice, and a finding is not proof of an error.";

/// Total dollar impact of the findings that have one.
pub fn total_impact(findings: &[Finding]) -> rust_decimal::Decimal {
    findings.iter().filter_map(|f| f.dollar_impact).sum()
}

/// One-sentence summary for the top of the results.
pub fn summary(case: &Case) -> String {
    let unverified = case.unverified_count();
    let unread = case.unread_page_count();
    let total = case.records.len();
    let mut caveats = String::new();
    if unread > 0 {
        caveats.push_str(&format!(
            " {unread} page{} couldn't be fully read by the model, so the results may be incomplete.",
            if unread == 1 { "" } else { "s" }
        ));
    }
    if unverified > 0 {
        caveats.push_str(&format!(
            " {unverified} of {total} extracted items couldn't be confirmed against the documents, so the results may be incomplete."
        ));
    }
    let complete = unread == 0 && unverified == 0;
    match case.findings.len() {
        0 if total == 0 && unread == 0 => {
            "Nothing could be read from these documents as a bill or EOB.".into()
        }
        0 if complete => {
            "No questions found. Every extracted item was confirmed against the documents.".into()
        }
        0 => format!("No questions found among the items that could be read.{caveats}"),
        n => format!(
            "{n} question{} worth asking, about {} in total.{caveats}",
            if n == 1 { "" } else { "s" },
            format_money(total_impact(&case.findings))
        ),
    }
}

pub fn to_markdown(inv: &Investigation) -> String {
    let case = &inv.case;
    let mut s = String::new();
    let _ = writeln!(s, "# Bill investigation\n\n{}\n", summary(case));
    let _ = writeln!(s, "## Documents\n");
    for d in &case.documents {
        let _ = writeln!(
            s,
            "- **{}** — {}, {} page(s)",
            d.name,
            d.kind.label(),
            d.pages.len()
        );
    }
    if !case.findings.is_empty() {
        let _ = writeln!(s, "\n## Questions worth asking\n");
        for (i, f) in case.findings.iter().enumerate() {
            let impact = f
                .dollar_impact
                .map(|d| format!(" — {}", format_money(d)))
                .unwrap_or_default();
            let _ = writeln!(
                s,
                "### {}. {}{impact}\n\n*{} priority.* {}\n",
                i + 1,
                f.title,
                f.severity.label(),
                f.explanation
            );
            let _ = writeln!(s, "Evidence:\n");
            for id in &f.evidence {
                if let Some(r) = case.record(id) {
                    let doc = case
                        .document(r.doc_id())
                        .map_or(r.doc_id(), |d| d.name.as_str());
                    let _ = writeln!(
                        s,
                        "> {} (page {}): `{}`",
                        doc,
                        r.source.page,
                        r.source.source_text.trim()
                    );
                }
            }
            s.push('\n');
        }
    }
    let unread: Vec<String> = case
        .documents
        .iter()
        .filter(|d| !d.unread_pages.is_empty())
        .map(|d| {
            let pages: Vec<String> = d.unread_pages.iter().map(u32::to_string).collect();
            format!("- {}: page(s) {}", d.name, pages.join(", "))
        })
        .collect();
    if !unread.is_empty() {
        let _ = writeln!(
            s,
            "## Pages the model couldn't fully read\n\n{}\n",
            unread.join("\n")
        );
    }
    let unconfirmed: Vec<_> = case
        .records
        .iter()
        .filter_map(|r| match &r.verification {
            Verification::Unverified(why) => Some((r, why)),
            _ => None,
        })
        .collect();
    if !unconfirmed.is_empty() {
        let _ = writeln!(s, "## Items that couldn't be confirmed\n");
        for (r, why) in unconfirmed {
            let _ = writeln!(
                s,
                "- page {}: `{}` — {why}",
                r.source.page,
                r.source.source_text.trim()
            );
        }
        s.push('\n');
    }
    for note in &inv.notes {
        let _ = writeln!(s, "*Note: {note}*\n");
    }
    let _ = writeln!(
        s,
        "---\n\nExtracted locally by {} ({} model calls). {DISCLAIMER}",
        inv.backend, inv.usage.calls
    );
    s
}

pub fn to_json(inv: &Investigation) -> String {
    serde_json::to_string_pretty(inv).expect("investigation serializes")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::Usage;
    use crate::model::*;
    use rust_decimal_macros::dec;

    fn inv(findings: Vec<Finding>, verified: bool) -> Investigation {
        let mut r = Record::new(
            RecordKind::BillLine,
            0,
            SourceRef {
                doc_id: "doc1".into(),
                page: 1,
                source_text: "10/13/2026 85025 $48.00".into(),
            },
            RecordData::Line(LineData::default()),
        );
        r.verification = if verified {
            Verification::Verified
        } else {
            Verification::Unverified("amount not printed".into())
        };
        Investigation {
            case: Case {
                documents: vec![Document {
                    unread_pages: vec![],
                    id: "doc1".into(),
                    name: "bill.pdf".into(),
                    kind: DocKind::Bill,
                    pages: vec![],
                }],
                records: vec![r],
                findings,
            },
            usage: Usage {
                input_tokens: 1,
                output_tokens: 1,
                calls: 3,
            },
            backend: "Ollama · test".into(),
            notes: vec![],
        }
    }

    fn finding() -> Finding {
        Finding {
            rule: "duplicate_charge".into(),
            title: "Charge for 85025 appears 2 times".into(),
            severity: Severity::High,
            explanation: "It may be worth asking.".into(),
            dollar_impact: Some(dec!(48)),
            evidence: vec!["doc1:bill_line:0".into()],
        }
    }

    #[test]
    fn summary_never_calls_an_unconfirmed_result_clean() {
        assert!(summary(&inv(vec![], true).case).starts_with("No questions found. Every"));
        let s = summary(&inv(vec![], false).case);
        assert!(
            s.contains("1 of 1 extracted items couldn't be confirmed"),
            "{s}"
        );
        assert!(!s.contains("Every extracted item"));
        let mut i = inv(vec![], true);
        i.case.documents[0].unread_pages = vec![2, 3];
        let s = summary(&i.case);
        assert!(s.contains("2 pages couldn't be fully read"), "{s}");
        assert!(to_markdown(&i).contains("- bill.pdf: page(s) 2, 3"));
        assert_eq!(
            summary(&inv(vec![finding()], true).case),
            "1 question worth asking, about $48.00 in total."
        );
    }

    #[test]
    fn markdown_shows_findings_evidence_and_disclaimer() {
        let md = to_markdown(&inv(vec![finding()], true));
        assert!(md.contains("### 1. Charge for 85025 appears 2 times — $48.00"));
        assert!(md.contains("> bill.pdf (page 1): `10/13/2026 85025 $48.00`"));
        assert!(md.contains(DISCLAIMER));
        assert!(md.contains("Ollama · test (3 model calls)"));
        assert!(!md.contains("couldn't be confirmed"));
        let md = to_markdown(&inv(vec![], false));
        assert!(md.contains("## Items that couldn't be confirmed"));
        assert!(md.contains("amount not printed"));
    }

    #[test]
    fn json_round_trips() {
        let i = inv(vec![finding()], true);
        let back: Investigation = serde_json::from_str(&to_json(&i)).unwrap();
        assert_eq!(back, i);
    }
}
