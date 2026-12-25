//! Checks that need only the bill.

use std::collections::{BTreeMap, BTreeSet};

use chrono::{Datelike, NaiveDate};
use rust_decimal::Decimal;

use super::{Check, TOLERANCE, all_of, norm_code, norm_modifiers, verified_of};
use crate::dates::parse_date;
use crate::model::{Case, Finding, Record, RecordKind, Severity};
use crate::money::{format_money, money_tokens, parse_money};
use crate::reference;
use crate::verify::{line_windows, window_problem};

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
            let mods = norm_modifiers(&line.modifiers);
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
        let mut windows: BTreeSet<(usize, usize)> = BTreeSet::new();
        for r in lines {
            for (w, text) in line_windows(&page.text, &r.source.source_text) {
                let prints_charge = money_tokens(&text).iter().any(|v| v.abs() == amount);
                if prints_charge && lines.iter().any(|l| window_problem(l, &text).is_none()) {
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

/// The same service billed at more than one price per unit on one bill.
///
/// Prices differ for good reasons, so this stays quiet unless the rows really are the
/// same service: same code, modifiers and calendar year (price lists change yearly), and
/// no differing descriptions. Codes that stand for "anything else" are left out.
pub struct UnevenUnitPrice;

struct PricedLine<'a> {
    record: &'a Record,
    units: Decimal,
    price: Decimal,
}

impl Check for UnevenUnitPrice {
    fn id(&self) -> &'static str {
        "uneven_unit_price"
    }

    fn run(&self, case: &Case) -> Vec<Finding> {
        let mut groups: BTreeMap<(String, String, BTreeSet<String>, i32), Vec<PricedLine>> =
            BTreeMap::new();
        for record in verified_of(case, RecordKind::BillLine) {
            let Some(line) = record.line() else { continue };
            let (Some(code), Some(day), Some(charge), Some(units)) = (
                norm_code(line.code.as_ref()),
                line.date.as_deref().and_then(parse_date),
                line.charge_value(),
                line.units.filter(|u| *u > 0).map(Decimal::from),
            ) else {
                continue;
            };
            // Credits and reversals are not prices.
            if charge <= Decimal::ZERO || !names_one_service(&code) {
                continue;
            }
            groups
                .entry((
                    record.doc_id().to_string(),
                    code,
                    norm_modifiers(&line.modifiers),
                    day.year(),
                ))
                .or_default()
                .push(PricedLine {
                    record,
                    units,
                    price: charge / units,
                });
        }
        groups
            .into_iter()
            .filter_map(|((_, code, _, _), lines)| {
                // One line per distinct price, in the order printed.
                let mut prices: Vec<&PricedLine> = vec![];
                for l in &lines {
                    if prices.iter().all(|p| (p.price - l.price).abs() > TOLERANCE) {
                        prices.push(l);
                    }
                }
                if prices.len() < 2 || !same_description(&lines) || may_be_misread(&lines) {
                    return None;
                }
                let lowest = prices.iter().map(|p| p.price).min()?;
                let extra: Decimal = lines.iter().map(|l| (l.price - lowest) * l.units).sum();
                let listed: Vec<String> = prices
                    .iter()
                    .map(|p| {
                        let date = p.record.line().and_then(|l| l.date.as_deref());
                        format!(
                            "{} per unit on {}",
                            format_money(p.price.round_dp(2)),
                            date.unwrap_or_default()
                        )
                    })
                    .collect();
                Some(Finding {
                    rule: self.id().into(),
                    title: format!("{code} is billed at {} different prices", prices.len()),
                    severity: Severity::Medium,
                    explanation: format!(
                        "Code {code} is billed at {}. It may be worth asking the provider why \
                         the price differs.",
                        join_and(&listed)
                    ),
                    dollar_impact: Some(extra.round_dp(2)),
                    evidence: lines.iter().map(|l| l.record.id.clone()).collect(),
                })
            })
            .collect()
    }
}

/// A lab panel billed together with tests that are already part of it.
///
/// Insurers expect the panel code to cover its tests, but a test can be repeated on the
/// same day for a good reason, which a modifier on its row shows. So this only compares
/// rows with the same modifiers, and never rows marked as repeat or separate services.
/// Rows need a date, a charge above zero and no reversal of the same code that day.
pub struct PanelPartBilled;

/// Modifiers for a repeated test (91), a separate service (59 and the X ones) or a
/// repeated procedure (76, 77).
const SEPARATE_SERVICE: [&str; 8] = ["59", "76", "77", "91", "XE", "XP", "XS", "XU"];

impl Check for PanelPartBilled {
    fn id(&self) -> &'static str {
        "panel_part_billed"
    }

    fn run(&self, case: &Case) -> Vec<Finding> {
        // One document, date and set of modifiers.
        type Visit = (String, NaiveDate, BTreeSet<String>);
        type RowsByCode<'a> = BTreeMap<String, Vec<(&'a Record, Decimal)>>;
        let mut days: BTreeMap<Visit, RowsByCode> = BTreeMap::new();
        for r in verified_of(case, RecordKind::BillLine) {
            let Some(line) = r.line() else { continue };
            let (Some(code), Some(day), Some(charge)) = (
                norm_code(line.code.as_ref()),
                line.date.as_deref().and_then(parse_date),
                line.charge_value(),
            ) else {
                continue;
            };
            let mods = norm_modifiers(&line.modifiers);
            if mods.iter().any(|m| SEPARATE_SERVICE.contains(&m.as_str())) {
                continue;
            }
            days.entry((r.doc_id().to_string(), day, mods))
                .or_default()
                .entry(code)
                .or_default()
                .push((r, charge));
        }
        let mut findings = vec![];
        for mut codes in days.into_values() {
            codes.retain(|_, rows| rows.iter().all(|(_, charge)| *charge > Decimal::ZERO));
            // Largest panel first, so a test counts once, under the panel that covers most.
            let mut panels: Vec<(usize, String)> = codes
                .keys()
                .filter_map(|c| Some((reference::panel_size(c)?, c.clone())))
                .collect();
            panels.sort_by(|a, b| b.cmp(a));
            for (_, panel) in panels {
                let Some(panel_rows) = codes.get(&panel).cloned() else {
                    continue; // already part of a larger panel
                };
                let parts: Vec<String> = codes
                    .keys()
                    .filter(|c| reference::is_part_of_panel(c, &panel))
                    .cloned()
                    .collect();
                if parts.is_empty() {
                    continue;
                }
                let part_rows: Vec<(&Record, Decimal)> = parts
                    .iter()
                    .filter_map(|c| codes.remove(c))
                    .flatten()
                    .collect();
                findings.push(self.finding(&panel, &panel_rows, &parts, &part_rows));
            }
        }
        findings
    }
}

impl PanelPartBilled {
    fn finding(
        &self,
        panel: &str,
        panel_rows: &[(&Record, Decimal)],
        parts: &[String],
        part_rows: &[(&Record, Decimal)],
    ) -> Finding {
        let named = |code: &str| match reference::lookup(code) {
            Some(info) => format!("{code} ({})", info.description),
            None => code.to_string(),
        };
        let one = parts.len() == 1;
        let title = if one {
            format!("{} is already part of {panel}", parts[0])
        } else {
            format!("{} codes are already part of {panel}", parts.len())
        };
        let date = panel_rows[0].0.line().and_then(|l| l.date.as_deref());
        Finding {
            rule: self.id().into(),
            title,
            severity: Severity::Medium,
            explanation: format!(
                "On {}, this bill charges for {} and also for {}, which {} normally included in \
                 that panel. It may be worth asking the provider whether {} done separately, \
                 such as on a second blood sample.",
                date.unwrap_or("the same day"),
                named(panel),
                join_and(&parts.iter().map(|c| named(c)).collect::<Vec<_>>()),
                if one { "is" } else { "are" },
                if one { "it was" } else { "they were" },
            ),
            dollar_impact: Some(part_rows.iter().map(|(_, charge)| *charge).sum()),
            evidence: panel_rows
                .iter()
                .chain(part_rows)
                .map(|(r, _)| r.id.clone())
                .collect(),
        }
    }
}

/// Whether a code is a CPT or HCPCS code for one particular service. Revenue codes
/// ("0250 Pharmacy") and catch-all codes ("unlisted", "unclassified drug") cover many
/// things, so their prices are expected to vary.
fn names_one_service(code: &str) -> bool {
    const CATCH_ALL: [&str; 9] = [
        "99070", "A4649", "A9150", "A9270", "C9399", "E1399", "J3490", "J3590", "J7999",
    ];
    let b = code.as_bytes();
    b.len() == 5
        && b[1..4].iter().all(u8::is_ascii_digit)
        && b[0].is_ascii_alphanumeric()
        && b[4].is_ascii_alphanumeric()
        && (b[0].is_ascii_digit() || b[4].is_ascii_digit())
        && !code.ends_with("99")
        && !CATCH_ALL.contains(&code)
}

/// False if any two rows describe the service differently.
fn same_description(lines: &[PricedLine]) -> bool {
    let words: BTreeSet<String> = lines
        .iter()
        .filter_map(|l| l.record.line()?.description.as_deref())
        .map(|d| {
            d.split(|c: char| !c.is_alphanumeric())
                .filter(|w| !w.is_empty())
                .map(str::to_lowercase)
                .collect::<Vec<_>>()
                .join(" ")
        })
        .filter(|d| !d.is_empty())
        .collect();
    words.len() <= 1
}

/// A row can print several amounts (charge, adjustment, balance). If a row also prints
/// what it would cost at another row's price, the reader may have picked the wrong
/// column, so the prices can't be compared.
fn may_be_misread(lines: &[PricedLine]) -> bool {
    lines.iter().any(|l| {
        let printed = money_tokens(&l.record.source.source_text);
        lines
            .iter()
            .filter(|other| (other.price - l.price).abs() > TOLERANCE)
            .any(|other| {
                let expected = other.price * l.units;
                printed
                    .iter()
                    .any(|v| (v.abs() - expected).abs() <= TOLERANCE)
            })
    })
}

fn join_and(items: &[String]) -> String {
    match items {
        [] => String::new(),
        [one] => one.clone(),
        [init @ .., last] => format!("{} and {last}", init.join(", ")),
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
    fn same_service_at_two_prices_is_flagged() {
        let case = bill_case(
            &[
                row("10/13/2026", "85025", 1, "$48.00"),
                row("10/20/2026", "85025", 2, "$124.00"),
                row("10/27/2026", "85025", 1, "$48.00"),
                row("10/20/2026", "80053", 1, "$95.00"),
            ],
            None,
        );
        let f = UnevenUnitPrice.run(&case);
        assert_eq!(f.len(), 1);
        assert_eq!(f[0].title, "85025 is billed at 2 different prices");
        assert!(
            f[0].explanation
                .contains("$48.00 per unit on 10/13/2026 and $62.00 per unit on 10/20/2026")
        );
        assert_eq!(f[0].dollar_impact, Some(dec!(28.00)), "2 units at $14 more");
        assert_eq!(f[0].evidence.len(), 3);
        assert!(f[0].explanation.contains("may be worth asking"));
    }

    #[test]
    fn three_prices_are_all_listed() {
        let case = bill_case(
            &[
                row("10/13/2026", "85025", 1, "$48.00"),
                row("10/14/2026", "85025", 1, "$50.00"),
                row("10/15/2026", "85025", 1, "$60.00"),
            ],
            None,
        );
        let f = UnevenUnitPrice.run(&case);
        assert!(
            f[0].explanation
                .contains("$48.00 per unit on 10/13/2026, $50.00 per unit on 10/14/2026 and $60")
        );
        assert_eq!(f[0].dollar_impact, Some(dec!(14.00)));
    }

    /// Runs the check on two rows for one code.
    fn uneven(a: Row, b: Row) -> usize {
        let case = bill_case(&[a, b], None);
        assert!(case.records.iter().all(|r| r.is_verified()));
        UnevenUnitPrice.run(&case).len()
    }

    #[test]
    fn ordinary_price_differences_are_silent() {
        let base = || row("10/13/2026", "85025", 1, "$48.00");
        assert_eq!(uneven(base(), row("10/20/2026", "85025", 1, "$62.00")), 1);
        // More units at the same price, including one that doesn't divide evenly.
        assert_eq!(uneven(base(), row("10/20/2026", "85025", 3, "$144.00")), 0);
        let third = row("10/20/2026", "85025", 3, "$100.00");
        assert_eq!(uneven(row("10/13/2026", "85025", 1, "$33.33"), third), 0);
        // A new year can bring a new price list.
        assert_eq!(uneven(base(), row("01/05/2027", "85025", 1, "$62.00")), 0);
        // A modifier can change what was done.
        let modified = Row {
            mods: &["26"],
            ..row("10/20/2026", "85025", 1, "$20.00")
        };
        assert_eq!(uneven(base(), modified), 0);
        // A reversal is not a price.
        assert_eq!(uneven(base(), row("10/20/2026", "85025", 1, "-$48.00")), 0);
    }

    #[test]
    fn codes_that_cover_many_things_are_silent() {
        for code in ["J3490", "99070", "84999", "0250", "J3590"] {
            let n = uneven(
                row("10/13/2026", code, 1, "$48.00"),
                row("10/20/2026", code, 1, "$62.00"),
            );
            assert_eq!(n, 0, "{code}");
        }
        for code in ["J1100", "0001A", "G0463", "99213"] {
            let n = uneven(
                row("10/13/2026", code, 1, "$48.00"),
                row("10/20/2026", code, 1, "$62.00"),
            );
            assert_eq!(n, 1, "{code}");
        }
    }

    #[test]
    fn uneven_price_needs_the_same_description_and_bill() {
        let rows = [
            row("10/13/2026", "85025", 1, "$48.00"),
            row("10/20/2026", "85025", 1, "$62.00"),
        ];
        let mut case = bill_case(&rows, None);
        if let crate::model::RecordData::Line(l) = &mut case.records[1].data {
            l.description = Some("Blood count, manual".into());
        }
        assert!(UnevenUnitPrice.run(&case).is_empty());

        let [a, b] = rows;
        let mut two_bills = Case::default();
        add_bill(&mut two_bills, "a", &[a], None);
        add_bill(&mut two_bills, "b", &[b], None);
        crate::verify::verify_case(&mut two_bills);
        assert!(UnevenUnitPrice.run(&two_bills).is_empty());
    }

    #[test]
    fn a_charge_read_from_the_wrong_column_is_not_a_price_difference() {
        let mut case = bill_case(
            &[
                row("10/13/2026", "85025", 1, "$48.00"),
                row("10/20/2026", "85025", 1, "$12.00"),
            ],
            None,
        );
        assert_eq!(UnevenUnitPrice.run(&case).len(), 1);
        // The second row really prints "$48.00  $12.00": charge, then balance.
        case.records[1].source.source_text = "10/20/2026  85025  Service  1  $48.00  $12.00".into();
        assert!(UnevenUnitPrice.run(&case).is_empty());
    }

    #[test]
    fn unverified_lines_do_not_set_a_price() {
        let mut case = bill_case(
            &[
                row("10/13/2026", "85025", 1, "$48.00"),
                row("10/20/2026", "85025", 1, "$62.00"),
            ],
            None,
        );
        case.records[1].verification = Verification::Unverified("x".into());
        assert!(UnevenUnitPrice.run(&case).is_empty());
    }

    #[test]
    fn a_test_billed_beside_its_panel_is_flagged() {
        let case = bill_case(
            &[
                row("10/13/2026", "82947", 1, "$22.00"),
                row("10/13/2026", "80053", 1, "$95.00"),
                row("10/13/2026", "83036", 1, "$41.00"),
            ],
            None,
        );
        let f = PanelPartBilled.run(&case);
        assert_eq!(f.len(), 1);
        assert_eq!(f[0].title, "82947 is already part of 80053");
        assert_eq!(
            f[0].explanation,
            "On 10/13/2026, this bill charges for 80053 (comprehensive metabolic panel) and also \
             for 82947 (glucose test), which is normally included in that panel. It may be worth \
             asking the provider whether it was done separately, such as on a second blood sample."
        );
        assert_eq!(f[0].dollar_impact, Some(dec!(22.00)));
        assert_eq!(f[0].evidence, vec!["bill:bill_line:1", "bill:bill_line:0"]);
    }

    #[test]
    fn each_test_counts_once_under_the_largest_panel() {
        // Glucose is in both panels, and the basic panel is inside the comprehensive one.
        let case = bill_case(
            &[
                row("10/13/2026", "80053", 1, "$95.00"),
                row("10/13/2026", "80048", 1, "$70.00"),
                row("10/13/2026", "82947", 1, "$22.00"),
                row("10/13/2026", "80061", 1, "$60.00"),
                row("10/13/2026", "84478", 1, "$18.00"),
            ],
            None,
        );
        let f = PanelPartBilled.run(&case);
        assert_eq!(f.len(), 2);
        assert_eq!(f[0].title, "2 codes are already part of 80053");
        assert!(f[0].explanation.contains(
            "for 80048 (basic metabolic panel) and 82947 (glucose test), which are normally"
        ));
        assert_eq!(f[0].dollar_impact, Some(dec!(92.00)));
        assert_eq!(f[1].title, "84478 is already part of 80061");
    }

    /// Runs the check on a comprehensive panel and one other row.
    fn beside_panel(other: Row) -> usize {
        let case = bill_case(&[row("10/13/2026", "80053", 1, "$95.00"), other], None);
        assert!(case.records.iter().all(|r| r.is_verified()));
        PanelPartBilled.run(&case).len()
    }

    #[test]
    fn tests_with_a_reason_to_be_separate_are_silent() {
        assert_eq!(beside_panel(row("10/13/2026", "82947", 1, "$22.00")), 1);
        assert_eq!(beside_panel(row("10/14/2026", "82947", 1, "$22.00")), 0);
        assert_eq!(beside_panel(row("10/13/2026", "82947", 1, "$0.00")), 0);
        assert_eq!(beside_panel(row("10/13/2026", "80061", 1, "$60.00")), 0);
        for m in ["91", "59", "XU", "76", "QW"] {
            let marked = Row {
                mods: &[m],
                ..row("10/13/2026", "82947", 1, "$22.00")
            };
            assert_eq!(beside_panel(marked), 0, "{m}");
        }
    }

    #[test]
    fn a_reversed_charge_or_free_panel_is_silent() {
        let reversed = bill_case(
            &[
                row("10/13/2026", "80053", 1, "$95.00"),
                row("10/13/2026", "82947", 1, "$22.00"),
                row("10/13/2026", "82947", 1, "-$22.00"),
            ],
            None,
        );
        assert!(PanelPartBilled.run(&reversed).is_empty());
        let listed_only = bill_case(
            &[
                row("10/13/2026", "80061", 1, "$0.00"),
                row("10/13/2026", "82465", 1, "$20.00"),
                row("10/13/2026", "84478", 1, "$18.00"),
            ],
            None,
        );
        assert!(PanelPartBilled.run(&listed_only).is_empty());
    }

    #[test]
    fn panel_and_test_must_be_verified_and_on_one_bill() {
        let rows = || {
            [
                row("10/13/2026", "80053", 1, "$95.00"),
                row("10/13/2026", "82947", 1, "$22.00"),
            ]
        };
        let mut case = bill_case(&rows(), None);
        case.records[1].verification = Verification::Unverified("x".into());
        assert!(PanelPartBilled.run(&case).is_empty());

        let [a, b] = rows();
        let mut two_bills = Case::default();
        add_bill(&mut two_bills, "a", &[a], None);
        add_bill(&mut two_bills, "b", &[b], None);
        crate::verify::verify_case(&mut two_bills);
        assert!(PanelPartBilled.run(&two_bills).is_empty());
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
