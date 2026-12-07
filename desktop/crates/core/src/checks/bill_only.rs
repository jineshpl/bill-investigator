//! Checks that need only the bill.

use std::collections::{BTreeMap, BTreeSet};

use chrono::NaiveDate;
use rust_decimal::Decimal;

use super::{Check, TOLERANCE, all_of, norm_code, verified_of};
use crate::dates::parse_date;
use crate::model::{Case, Finding, Record, RecordKind, Severity};
use crate::money::{format_money, money_tokens, parse_money};
use crate::reference;
use crate::verify::{find_windows, normalize, window_problem};

/// Same code, modifiers, date and charge on two or more rows of one bill.
///
/// A group of n records flags only if the row is printed at least n times on
/// the cited pages, so one printed row extracted twice is not a duplicate.
/// Groups never span documents: two copies of a statement are not duplicates.
pub struct DuplicateCharge;

type DupKey = (String, NaiveDate, String, BTreeSet<String>, Decimal);

impl Check for DuplicateCharge {
    fn id(&self) -> &'static str {
        "duplicate_charge"
    }

    fn run(&self, case: &Case) -> Vec<Finding> {
        let mut groups: BTreeMap<DupKey, Vec<&Record>> = BTreeMap::new();
        for r in verified_of(case, RecordKind::BillLine) {
            let Some(line) = r.line() else { continue };
            let (Some(code), Some(day), Some(charge)) = (
                norm_code(line.code.as_ref()),
                line.date.as_deref().and_then(parse_date),
                line.charge_value(),
            ) else {
                continue;
            };
            let mods = line
                .modifiers
                .iter()
                .map(|m| m.trim().to_ascii_uppercase())
                .filter(|m| !m.is_empty())
                .collect();
            groups
                .entry((r.doc_id().to_string(), day, code, mods, charge))
                .or_default()
                .push(r);
        }
        groups
            .into_iter()
            .filter(|(key, lines)| {
                lines.len() >= 2 && printed_times(case, lines, key.4) >= lines.len()
            })
            .map(|((_, _, code, _, charge), lines)| {
                let n = lines.len();
                let printed_date = lines[0]
                    .line()
                    .and_then(|l| l.date.clone())
                    .unwrap_or_default();
                Finding {
                    rule: self.id().into(),
                    title: format!("Charge for {code} appears {n} times"),
                    severity: Severity::High,
                    explanation: format!(
                        "This charge appears {n} times for the same service on {printed_date}: \
                         code {code}, {} each. It may be worth asking the provider whether \
                         the service was performed more than once.",
                        format_money(charge)
                    ),
                    dollar_impact: Some(charge * Decimal::from(n - 1)),
                    evidence: lines.iter().map(|r| r.id.clone()).collect(),
                }
            })
            .collect()
    }
}

/// How many separate printed rows on the cited pages carry these records.
fn printed_times(case: &Case, lines: &[&Record], charge: Decimal) -> usize {
    let Some(doc) = case.document(lines[0].doc_id()) else {
        return 0;
    };
    let pages: BTreeSet<u32> = lines.iter().map(|r| r.source.page).collect();
    let amount = charge.abs();
    let mut count = 0;
    for page in doc.pages.iter().filter(|p| pages.contains(&p.number)) {
        let norm = normalize(&page.text);
        let mut windows: BTreeSet<(usize, usize)> = BTreeSet::new();
        for r in lines {
            for w in find_windows(&norm, &r.source.source_text) {
                let text = &norm[w.clone()];
                let prints_charge = money_tokens(text).iter().any(|v| v.abs() == amount);
                if prints_charge && lines.iter().any(|l| window_problem(l, text).is_none()) {
                    windows.insert((w.start, w.end));
                }
            }
        }
        // Overlapping windows are the same printed row.
        let mut last_end = 0;
        for (start, end) in windows {
            if start >= last_end {
                count += 1;
                last_end = end;
            }
        }
    }
    count
}

/// The line charges don't add up to the stated total, or the balance doesn't
/// follow from total − adjustments − payments.
pub struct TotalsDontAddUp;

impl Check for TotalsDontAddUp {
    fn id(&self) -> &'static str {
        "totals_dont_add_up"
    }

    fn run(&self, case: &Case) -> Vec<Finding> {
        let all_headers = all_of(case, RecordKind::BillHeader);
        let mut findings = vec![];
        for header in verified_of(case, RecordKind::BillHeader) {
            let doc = header.doc_id();
            // More than one totals block in a document is ambiguous: say nothing.
            if all_headers.iter().filter(|h| h.doc_id() == doc).count() > 1 {
                continue;
            }
            let Some(h) = header.header() else { continue };
            let Some(total) = h.total_charges.as_deref().and_then(parse_money) else {
                continue;
            };
            let doc_lines: Vec<&Record> = all_of(case, RecordKind::BillLine)
                .into_iter()
                .filter(|r| r.doc_id() == doc)
                .collect();
            let mut problems = vec![];
            let mut diffs = vec![];
            let mut evidence = vec![header.id.clone()];

            // The sum is meaningful only if every page was read and every line verified.
            let fully_read = case
                .document(doc)
                .is_some_and(|d| d.unread_pages.is_empty());
            if h.is_itemized != Some(false)
                && fully_read
                && !doc_lines.is_empty()
                && doc_lines.iter().all(|r| r.is_verified())
            {
                let charges: Option<Vec<Decimal>> =
                    doc_lines.iter().map(|r| r.line()?.charge_value()).collect();
                if let Some(charges) = charges {
                    let sum: Decimal = charges.iter().sum();
                    let diff = (sum - total).abs();
                    if diff > TOLERANCE {
                        diffs.push(diff);
                        problems.push(format!(
                            "the line charges add up to {}, but the stated total charges are {}",
                            format_money(sum),
                            format_money(total)
                        ));
                        evidence.extend(doc_lines.iter().map(|r| r.id.clone()));
                    }
                }
            }

            if let Some(balance) = h.balance_due.as_deref().and_then(parse_money) {
                let amount = |a: &Option<String>| {
                    a.as_deref().and_then(parse_money).unwrap_or_default().abs()
                };
                let expected = total - amount(&h.adjustments) - amount(&h.payments);
                let diff = (expected - balance).abs();
                if diff > TOLERANCE {
                    diffs.push(diff);
                    problems.push(format!(
                        "total charges less adjustments and payments come to {}, but the \
                         stated balance due is {}",
                        format_money(expected),
                        format_money(balance)
                    ));
                }
            }

            if !problems.is_empty() {
                findings.push(Finding {
                    rule: self.id().into(),
                    title: "Bill totals do not match".into(),
                    severity: Severity::Medium,
                    explanation: format!(
                        "On this bill, {}. It may be worth asking the provider for a corrected statement.",
                        problems.join("; and ")
                    ),
                    dollar_impact: diffs.into_iter().max().map(|d| d.round_dp(2)),
                    evidence,
                });
            }
        }
        findings
    }
}

/// More units billed for a code on one day than our reference list expects.
pub struct UnitsOutlier;

impl Check for UnitsOutlier {
    fn id(&self) -> &'static str {
        "units_outlier"
    }

    fn run(&self, case: &Case) -> Vec<Finding> {
        verified_of(case, RecordKind::BillLine)
            .into_iter()
            .filter_map(|r| {
                let line = r.line()?;
                let code = norm_code(line.code.as_ref())?;
                let units = line.units?;
                let limit = reference::lookup(&code)?.max_units_per_day?;
                if units <= limit {
                    return None;
                }
                let impact = line
                    .charge_value()
                    .map(|c| (c * Decimal::from(units - limit) / Decimal::from(units)).round_dp(2));
                Some(Finding {
                    rule: self.id().into(),
                    title: format!("{units} units billed for {code}"),
                    severity: Severity::Medium,
                    explanation: format!(
                        "Code {code} is billed with {units} units on {}. The usual maximum in \
                         our reference list is {limit} per day. It may be worth asking the \
                         provider to confirm the number of units.",
                        line.date.as_deref().unwrap_or("the service date")
                    ),
                    dollar_impact: impact,
                    evidence: vec![r.id.clone()],
                })
            })
            .collect()
    }
}

/// The bill is a summary: it lists no individual services.
pub struct SummaryBillOnly;

impl Check for SummaryBillOnly {
    fn id(&self) -> &'static str {
        "summary_bill_only"
    }

    fn run(&self, case: &Case) -> Vec<Finding> {
        verified_of(case, RecordKind::BillHeader)
            .into_iter()
            .filter(|h| h.header().and_then(|d| d.is_itemized) == Some(false))
            .map(|h| Finding {
                rule: self.id().into(),
                title: "Bill is a summary without itemized charges".into(),
                severity: Severity::Low,
                explanation: "This bill does not list individual services, so the charges \
                              cannot be checked line by line. An itemized bill can be \
                              requested from the provider."
                    .into(),
                dollar_impact: None,
                evidence: vec![h.id.clone()],
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::checks::testkit::*;
    use crate::model::{HeaderData, Verification};
    use rust_decimal_macros::dec;

    #[test]
    fn duplicate_printed_twice_is_flagged() {
        let r = row("10/13/2026", "85025", 1, "$48.00");
        let case = bill_case(&[r, row("10/13/2026", "85025", 1, "$48.00")], None);
        let f = DuplicateCharge.run(&case);
        assert_eq!(f.len(), 1);
        assert_eq!(f[0].dollar_impact, Some(dec!(48.00)));
        assert_eq!(f[0].evidence, vec!["bill:bill_line:0", "bill:bill_line:1"]);
        assert!(f[0].explanation.contains("may be worth asking"));
    }

    #[test]
    fn one_printed_row_extracted_twice_is_not_flagged() {
        let r = row("10/13/2026", "85025", 1, "$48.00");
        let mut case = bill_case(&[r], None);
        let mut copy = case.records[0].clone();
        copy.id = "bill:bill_line:1".into();
        case.records.push(copy);
        assert!(DuplicateCharge.run(&case).is_empty());
    }

    #[test]
    fn same_bill_uploaded_twice_is_not_flagged() {
        let rows = [row("10/13/2026", "85025", 1, "$48.00")];
        let mut case = Case::default();
        add_bill(&mut case, "a", &rows, None);
        add_bill(&mut case, "b", &rows, None);
        crate::verify::verify_case(&mut case);
        assert!(DuplicateCharge.run(&case).is_empty());
    }

    #[test]
    fn different_modifiers_or_dates_are_not_duplicates() {
        let rt = Row {
            mods: &["RT"],
            ..row("10/13/2026", "73560", 1, "$210.00")
        };
        let lt = Row {
            mods: &["LT"],
            ..row("10/13/2026", "73560", 1, "$210.00")
        };
        let other_day = row("10/14/2026", "85025", 1, "$48.00");
        let case = bill_case(
            &[rt, lt, row("10/13/2026", "85025", 1, "$48.00"), other_day],
            None,
        );
        assert!(DuplicateCharge.run(&case).is_empty());
    }

    #[test]
    fn unverified_records_are_ignored() {
        let r = row("10/13/2026", "85025", 1, "$48.00");
        let mut case = bill_case(&[r, row("10/13/2026", "85025", 1, "$48.00")], None);
        case.records[1].verification = Verification::Unverified("x".into());
        assert!(DuplicateCharge.run(&case).is_empty());
    }

    fn header(total: &str, adj: Option<&str>, pay: Option<&str>, bal: Option<&str>) -> HeaderData {
        HeaderData {
            total_charges: Some(total.into()),
            adjustments: adj.map(Into::into),
            payments: pay.map(Into::into),
            balance_due: bal.map(Into::into),
            is_itemized: Some(true),
            ..Default::default()
        }
    }

    #[test]
    fn totals_that_add_up_are_silent() {
        let rows = [
            row("10/13/2026", "99213", 1, "$165.00"),
            row("10/13/2026", "85025", 1, "$48.00"),
        ];
        let case = bill_case(
            &rows,
            Some(header(
                "$213.00",
                Some("(13.00)"),
                Some("$50.00"),
                Some("$150.00"),
            )),
        );
        assert!(
            case.records.iter().all(|r| r.is_verified()),
            "{:#?}",
            case.records
        );
        assert!(TotalsDontAddUp.run(&case).is_empty());
    }

    #[test]
    fn line_sum_mismatch_is_flagged() {
        let rows = [
            row("10/13/2026", "99213", 1, "$165.00"),
            row("10/13/2026", "85025", 1, "$48.00"),
        ];
        let case = bill_case(&rows, Some(header("$263.00", None, None, Some("$263.00"))));
        let f = TotalsDontAddUp.run(&case);
        assert_eq!(rules(&f), vec!["totals_dont_add_up"]);
        assert_eq!(f[0].dollar_impact, Some(dec!(50.00)));
        assert!(f[0].explanation.contains("$213.00"));
    }

    #[test]
    fn balance_mismatch_is_flagged() {
        let rows = [row("10/13/2026", "99213", 1, "$165.00")];
        let case = bill_case(
            &rows,
            Some(header("$165.00", Some("$15.00"), None, Some("$160.00"))),
        );
        let f = TotalsDontAddUp.run(&case);
        assert_eq!(f.len(), 1);
        assert_eq!(f[0].dollar_impact, Some(dec!(10.00)));
    }

    #[test]
    fn line_sum_skipped_when_any_line_unverified() {
        let rows = [
            row("10/13/2026", "99213", 1, "$165.00"),
            row("10/13/2026", "85025", 1, "$48.00"),
        ];
        let mut case = bill_case(&rows, Some(header("$213.00", None, None, None)));
        case.records[1].verification = Verification::Unverified("x".into());
        // Only $165.00 verified, but the sum is not attempted.
        assert!(TotalsDontAddUp.run(&case).is_empty());
    }

    #[test]
    fn line_sum_skipped_when_a_page_was_not_read() {
        let rows = [row("10/13/2026", "99213", 1, "$165.00")];
        let mut case = bill_case(&rows, Some(header("$213.00", None, None, None)));
        assert_eq!(TotalsDontAddUp.run(&case).len(), 1, "fires when complete");
        case.documents[0].unread_pages = vec![2];
        assert!(TotalsDontAddUp.run(&case).is_empty());
    }

    #[test]
    fn units_over_reference_maximum_are_flagged() {
        let case = bill_case(
            &[
                row("10/13/2026", "85025", 3, "$144.00"),
                row("10/13/2026", "96372", 4, "$100.00"),
            ],
            None,
        );
        let f = UnitsOutlier.run(&case);
        assert_eq!(f.len(), 1);
        assert_eq!(f[0].title, "3 units billed for 85025");
        assert_eq!(f[0].dollar_impact, Some(dec!(96.00)));
    }

    #[test]
    fn summary_bill_is_flagged() {
        let mut h = header("$500.00", None, None, Some("$500.00"));
        h.is_itemized = Some(false);
        let case = bill_case(&[], Some(h));
        assert_eq!(
            rules(&SummaryBillOnly.run(&case)),
            vec!["summary_bill_only"]
        );
        assert!(TotalsDontAddUp.run(&case).is_empty());
    }
}
