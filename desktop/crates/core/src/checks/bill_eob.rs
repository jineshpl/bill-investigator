//! Checks that compare the bill with the insurer's explanation of benefits.
//!
//! These lean toward silence: when the documents are ambiguous (several
//! totals blocks, split or combined services, unreadable EOB lines) the
//! checks say nothing rather than guess.

use chrono::NaiveDate;
use rust_decimal::Decimal;

use super::{Check, TOLERANCE, all_of, norm_code, verified_of};
use crate::dates::parse_date;
use crate::model::{Case, DocKind, Finding, Record, RecordKind, Severity};
use crate::money::{format_money, parse_money};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MatchMethod {
    /// Same service date, code and modifiers.
    DateCode,
    /// Same code and modifiers where one side prints no date (many EOBs
    /// print the date once per claim, not per row).
    CodeUndated,
    /// Same service date and billed amount; used only when a side has no code.
    DateAmount,
    None,
}

#[derive(Debug, Clone)]
pub struct LineMatch<'a> {
    pub bill: &'a Record,
    pub eob: Option<&'a Record>,
    pub method: MatchMethod,
}

fn day(r: &Record) -> Option<NaiveDate> {
    r.line()?.date.as_deref().and_then(parse_date)
}

fn code(r: &Record) -> Option<String> {
    norm_code(r.line()?.code.as_ref())
}

fn mods(r: &Record) -> Vec<String> {
    let mut m: Vec<String> = r
        .line()
        .map(|l| {
            l.modifiers
                .iter()
                .map(|m| m.trim().to_ascii_uppercase())
                .collect()
        })
        .unwrap_or_default();
    m.retain(|x| !x.is_empty());
    m.sort();
    m
}

fn key(r: &Record) -> (Option<NaiveDate>, Option<String>) {
    (day(r), code(r))
}

fn same_day(a: &Record, b: &Record) -> bool {
    day(a).is_some() && day(a) == day(b)
}

fn by_date_code(bill: &Record, eob: &Record) -> bool {
    code(bill).is_some()
        && code(bill) == code(eob)
        && mods(bill) == mods(eob)
        && same_day(bill, eob)
}

fn by_code_undated(bill: &Record, eob: &Record) -> bool {
    (day(bill).is_none() || day(eob).is_none())
        && code(bill).is_some()
        && code(bill) == code(eob)
        && mods(bill) == mods(eob)
}

fn by_date_amount(bill: &Record, eob: &Record) -> bool {
    // Both coded: a conflict in code or modifiers never falls back to amounts.
    if code(bill).is_some() && code(eob).is_some() {
        return false;
    }
    let charge = bill.line().and_then(|l| l.charge_value());
    charge.is_some() && charge == eob.line().and_then(|l| l.charge_value()) && same_day(bill, eob)
}

type MatchPred = fn(&Record, &Record) -> bool;

/// One match per bill line, one-to-one: first by date+code+modifiers, then
/// by date+amount for lines without a code.
pub fn match_lines<'a>(bill_lines: &[&'a Record], eob_lines: &[&'a Record]) -> Vec<LineMatch<'a>> {
    let mut used = vec![false; eob_lines.len()];
    let mut out: Vec<Option<LineMatch<'a>>> = vec![None; bill_lines.len()];
    let passes: [(MatchMethod, MatchPred); 3] = [
        (MatchMethod::DateCode, by_date_code),
        (MatchMethod::CodeUndated, by_code_undated),
        (MatchMethod::DateAmount, by_date_amount),
    ];
    for (method, pred) in passes {
        for (i, bill) in bill_lines.iter().enumerate() {
            if out[i].is_some() {
                continue;
            }
            if let Some(j) = (0..eob_lines.len()).find(|&j| !used[j] && pred(bill, eob_lines[j])) {
                used[j] = true;
                out[i] = Some(LineMatch {
                    bill,
                    eob: Some(eob_lines[j]),
                    method,
                });
            }
        }
    }
    out.into_iter()
        .zip(bill_lines)
        .map(|(m, bill)| {
            m.unwrap_or(LineMatch {
                bill,
                eob: None,
                method: MatchMethod::None,
            })
        })
        .collect()
}

/// The one verified bill header and EOB header, or `None` when there is not
/// exactly one of each.
fn single_headers(case: &Case) -> Option<(&Record, &Record)> {
    if all_of(case, RecordKind::BillHeader).len() != 1
        || all_of(case, RecordKind::EobHeader).len() != 1
    {
        return None;
    }
    let bill = *verified_of(case, RecordKind::BillHeader).first()?;
    let eob = *verified_of(case, RecordKind::EobHeader).first()?;
    Some((bill, eob))
}

fn money_of(a: &Option<String>) -> Option<Decimal> {
    a.as_deref().and_then(parse_money)
}

/// The bill asks for more than the EOB says the patient owes.
pub struct BillEobAmountMismatch;

impl Check for BillEobAmountMismatch {
    fn id(&self) -> &'static str {
        "bill_eob_amount_mismatch"
    }

    fn run(&self, case: &Case) -> Vec<Finding> {
        let mut findings = vec![];
        if let Some((bill, eob)) = single_headers(case) {
            let balance = bill.header().and_then(|h| money_of(&h.balance_due));
            let owed = eob
                .header()
                .and_then(|h| money_of(&h.patient_responsibility));
            if let (Some(balance), Some(owed)) = (balance, owed) {
                let excess = balance - owed;
                if excess > TOLERANCE {
                    findings.push(Finding {
                        rule: self.id().into(),
                        title: "Balance due is higher than the EOB patient responsibility".into(),
                        severity: Severity::High,
                        explanation: format!(
                            "The bill states a balance due of {}, while the EOB lists a total \
                             patient responsibility of {}. It may be worth asking the provider \
                             to explain the difference.",
                            format_money(balance),
                            format_money(owed)
                        ),
                        dollar_impact: Some(excess.round_dp(2)),
                        evidence: vec![bill.id.clone(), eob.id.clone()],
                    });
                }
            }
        }

        let bill_lines = all_of(case, RecordKind::BillLine);
        let eob_lines = all_of(case, RecordKind::EobLine);
        for m in match_lines(&bill_lines, &eob_lines) {
            let Some(eob) = m.eob else { continue };
            if !(m.bill.is_verified() && eob.is_verified()) {
                continue;
            }
            // Split or combined services: a one-to-one comparison means nothing.
            if bill_lines.iter().filter(|b| key(b) == key(m.bill)).count() > 1
                || eob_lines.iter().filter(|e| key(e) == key(eob)).count() > 1
            {
                continue;
            }
            let balance = m.bill.line().and_then(|l| l.balance_value());
            let owed = eob.line().and_then(|l| l.patient_responsibility_value());
            let (Some(balance), Some(owed)) = (balance, owed) else {
                continue;
            };
            let excess = balance - owed;
            if excess <= TOLERANCE {
                continue;
            }
            let code = code(m.bill).unwrap_or_else(|| "this service".into());
            let date = m
                .bill
                .line()
                .and_then(|l| l.date.clone())
                .unwrap_or_default();
            findings.push(Finding {
                rule: self.id().into(),
                title: format!("Line balance for {code} differs from the EOB"),
                severity: Severity::High,
                explanation: format!(
                    "The bill shows a balance of {} for {code} on {date}, while the EOB lists \
                     a patient responsibility of {} for it. It may be worth asking the \
                     provider to explain the difference.",
                    format_money(balance),
                    format_money(owed)
                ),
                dollar_impact: Some(excess.round_dp(2)),
                evidence: vec![m.bill.id.clone(), eob.id.clone()],
            });
        }
        findings
    }
}

/// A billed service that does not appear on the EOB.
pub struct BilledNotOnEob;

impl Check for BilledNotOnEob {
    fn id(&self) -> &'static str {
        "billed_not_on_eob"
    }

    fn run(&self, case: &Case) -> Vec<Finding> {
        if all_of(case, RecordKind::EobHeader).is_empty() {
            return vec![];
        }
        let eob_lines = all_of(case, RecordKind::EobLine);
        // No line items, or an unreadable line or page that could hold the
        // missing match: do not guess.
        let eob_unread = case
            .documents
            .iter()
            .any(|d| d.kind == DocKind::Eob && !d.unread_pages.is_empty());
        if eob_unread || eob_lines.is_empty() || eob_lines.iter().any(|r| !r.is_verified()) {
            return vec![];
        }
        let bill_lines = all_of(case, RecordKind::BillLine);
        match_lines(&bill_lines, &eob_lines)
            .into_iter()
            .filter(|m| m.method == MatchMethod::None && m.bill.is_verified())
            .filter(|m| {
                let k = key(m.bill);
                // No date to compare, or an EOB line covers this date and code (split or combined).
                // An undated EOB row with the same code may be this service, too.
                k.0.is_some()
                    && !eob_lines
                        .iter()
                        .any(|e| key(e) == k || (day(e).is_none() && code(e) == k.1))
            })
            .map(|m| {
                let line = m.bill.line();
                let code = code(m.bill).unwrap_or_else(|| "a service".into());
                let charge = line.and_then(|l| l.charge_value());
                let amount = charge
                    .map(|c| format!(" ({})", format_money(c)))
                    .unwrap_or_default();
                let date = line.and_then(|l| l.date.clone()).unwrap_or_default();
                Finding {
                    rule: self.id().into(),
                    title: format!("Billed line {code} not found on the EOB"),
                    severity: Severity::Medium,
                    explanation: format!(
                        "The bill lists a charge for {code}{amount} on {date} that we could not \
                         find on the EOB. It may be worth asking the provider or the plan \
                         whether this service was submitted for the claim."
                    ),
                    dollar_impact: charge,
                    evidence: vec![m.bill.id.clone()],
                }
            })
            .collect()
    }
}

/// The plan paid more than the bill shows as credited.
pub struct PaymentNotCredited;

impl Check for PaymentNotCredited {
    fn id(&self) -> &'static str {
        "payment_not_credited"
    }

    fn run(&self, case: &Case) -> Vec<Finding> {
        let Some((bill, eob)) = single_headers(case) else {
            return vec![];
        };
        let (Some(b), Some(e)) = (bill.header(), eob.header()) else {
            return vec![];
        };
        let (Some(payments), Some(plan_paid)) = (money_of(&b.payments), money_of(&e.plan_paid))
        else {
            return vec![];
        };
        if plan_paid <= Decimal::ZERO {
            return vec![];
        }
        let credited = payments.abs() + money_of(&b.adjustments).unwrap_or_default().abs();
        let shortfall = plan_paid - credited;
        if shortfall <= TOLERANCE {
            return vec![];
        }
        vec![Finding {
            rule: self.id().into(),
            title: "Plan payment may not be reflected on the bill".into(),
            severity: Severity::High,
            explanation: format!(
                "The EOB shows the plan paid {}, while the bill shows payments and adjustments \
                 totaling {}. It may be worth asking the provider whether the plan's payment \
                 has been applied.",
                format_money(plan_paid),
                format_money(credited)
            ),
            dollar_impact: Some(shortfall.round_dp(2)),
            evidence: vec![bill.id.clone(), eob.id.clone()],
        }]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::checks::testkit::*;
    use crate::model::{HeaderData, Verification};
    use crate::verify::verify_case;
    use rust_decimal_macros::dec;

    fn bill_header(total: &str, adj: &str, pay: &str, bal: &str) -> HeaderData {
        HeaderData {
            total_charges: Some(total.into()),
            adjustments: Some(adj.into()),
            payments: Some(pay.into()),
            balance_due: Some(bal.into()),
            is_itemized: Some(true),
            ..Default::default()
        }
    }

    fn eob_header(total: &str, paid: &str, owed: &str) -> HeaderData {
        HeaderData {
            total_charges: Some(total.into()),
            plan_paid: Some(paid.into()),
            patient_responsibility: Some(owed.into()),
            ..Default::default()
        }
    }

    fn case_with(bill_rows: &[Row], bh: HeaderData, eob_rows: &[EobRow], eh: HeaderData) -> Case {
        let mut case = Case::default();
        add_bill(&mut case, "bill", bill_rows, Some(bh));
        add_eob(&mut case, "eob", eob_rows, Some(eh));
        verify_case(&mut case);
        assert!(
            case.records.iter().all(|r| r.is_verified()),
            "fixture should verify: {:#?}",
            case.records
                .iter()
                .filter(|r| !r.is_verified())
                .collect::<Vec<_>>()
        );
        case
    }

    fn consistent() -> Case {
        case_with(
            &[
                row("10/13/2026", "99213", 1, "$165.00"),
                row("10/13/2026", "85025", 1, "$48.00"),
            ],
            bill_header("$213.00", "(63.00)", "$100.00", "$50.00"),
            &[
                eob_row("10/13/2026", "99213", "$165.00", "$40.00"),
                eob_row("10/13/2026", "85025", "$48.00", "$10.00"),
            ],
            eob_header("$213.00", "$100.00", "$50.00"),
        )
    }

    #[test]
    fn consistent_bill_and_eob_are_silent() {
        let case = consistent();
        assert!(BillEobAmountMismatch.run(&case).is_empty());
        assert!(BilledNotOnEob.run(&case).is_empty());
        assert!(PaymentNotCredited.run(&case).is_empty());
    }

    #[test]
    fn balance_above_patient_responsibility_is_flagged() {
        let case = case_with(
            &[row("10/13/2026", "99213", 1, "$165.00")],
            bill_header("$165.00", "(25.00)", "$0.00", "$140.00"),
            &[eob_row("10/13/2026", "99213", "$165.00", "$40.00")],
            eob_header("$165.00", "$100.00", "$40.00"),
        );
        let f = BillEobAmountMismatch.run(&case);
        assert_eq!(f.len(), 1);
        assert_eq!(f[0].dollar_impact, Some(dec!(100.00)));
        assert_eq!(
            f[0].evidence,
            vec!["bill:bill_header:0", "eob:eob_header:0"]
        );
    }

    #[test]
    fn billed_line_missing_from_eob_is_flagged() {
        let case = case_with(
            &[
                row("10/13/2026", "99213", 1, "$165.00"),
                row("10/13/2026", "36415", 1, "$15.00"),
            ],
            bill_header("$180.00", "(65.00)", "$100.00", "$15.00"),
            &[eob_row("10/13/2026", "99213", "$165.00", "$0.00")],
            eob_header("$165.00", "$100.00", "$0.00"),
        );
        let f = BilledNotOnEob.run(&case);
        assert_eq!(rules(&f), vec!["billed_not_on_eob"]);
        assert_eq!(f[0].evidence, vec!["bill:bill_line:1"]);
        assert_eq!(f[0].dollar_impact, Some(dec!(15.00)));
    }

    #[test]
    fn unverified_eob_line_silences_billed_not_on_eob() {
        let mut case = case_with(
            &[
                row("10/13/2026", "99213", 1, "$165.00"),
                row("10/13/2026", "36415", 1, "$15.00"),
            ],
            bill_header("$180.00", "(65.00)", "$100.00", "$15.00"),
            &[eob_row("10/13/2026", "99213", "$165.00", "$0.00")],
            eob_header("$165.00", "$100.00", "$0.00"),
        );
        case.records
            .iter_mut()
            .find(|r| r.kind == RecordKind::EobLine)
            .unwrap()
            .verification = Verification::Unverified("x".into());
        assert!(BilledNotOnEob.run(&case).is_empty());
    }

    #[test]
    fn unread_eob_page_silences_billed_not_on_eob() {
        let mut case = case_with(
            &[
                row("10/13/2026", "99213", 1, "$165.00"),
                row("10/13/2026", "36415", 1, "$15.00"),
            ],
            bill_header("$180.00", "(65.00)", "$100.00", "$15.00"),
            &[eob_row("10/13/2026", "99213", "$165.00", "$0.00")],
            eob_header("$165.00", "$100.00", "$0.00"),
        );
        assert_eq!(BilledNotOnEob.run(&case).len(), 1, "fires when complete");
        let eob = case.documents.iter_mut().find(|d| d.id == "eob").unwrap();
        eob.unread_pages = vec![2];
        assert!(BilledNotOnEob.run(&case).is_empty());
    }

    #[test]
    fn undated_eob_rows_match_by_code() {
        let mut case = case_with(
            &[
                row("10/13/2026", "99213", 1, "$165.00"),
                row("10/13/2026", "36415", 1, "$15.00"),
            ],
            bill_header("$180.00", "(65.00)", "$100.00", "$15.00"),
            &[
                eob_row("10/13/2026", "99213", "$165.00", "$0.00"),
                eob_row("10/13/2026", "36415", "$15.00", "$15.00"),
            ],
            eob_header("$180.00", "$100.00", "$15.00"),
        );
        // The model read the EOB rows without their dates.
        for r in case
            .records
            .iter_mut()
            .filter(|r| r.kind == RecordKind::EobLine)
        {
            if let crate::model::RecordData::Line(l) = &mut r.data {
                l.date = None;
            }
        }
        let bills = all_of(&case, RecordKind::BillLine);
        let eobs = all_of(&case, RecordKind::EobLine);
        assert!(
            match_lines(&bills, &eobs)
                .iter()
                .all(|m| m.method == MatchMethod::CodeUndated)
        );
        assert!(
            BilledNotOnEob.run(&case).is_empty(),
            "no false 'not on EOB'"
        );
    }

    #[test]
    fn conflicting_modifiers_never_fall_back_to_amounts() {
        let rt = Row {
            mods: &["RT"],
            ..row("10/13/2026", "73560", 1, "$210.00")
        };
        let mut case = Case::default();
        add_bill(&mut case, "bill", &[rt], None);
        add_eob(
            &mut case,
            "eob",
            &[eob_row("10/13/2026", "73560", "$210.00", "$0.00")],
            None,
        );
        verify_case(&mut case);
        let bills = all_of(&case, RecordKind::BillLine);
        let eobs = all_of(&case, RecordKind::EobLine);
        let m = match_lines(&bills, &eobs);
        assert_eq!(m[0].method, MatchMethod::None);
    }

    #[test]
    fn plan_payment_not_credited_is_flagged() {
        let case = case_with(
            &[row("10/13/2026", "99213", 1, "$165.00")],
            bill_header("$165.00", "(25.00)", "$0.00", "$140.00"),
            &[eob_row("10/13/2026", "99213", "$165.00", "$40.00")],
            eob_header("$165.00", "$100.00", "$40.00"),
        );
        let f = PaymentNotCredited.run(&case);
        assert_eq!(f.len(), 1);
        assert_eq!(f[0].dollar_impact, Some(dec!(75.00)));
    }

    #[test]
    fn two_bill_headers_silence_claim_level_checks() {
        let mut case = case_with(
            &[row("10/13/2026", "99213", 1, "$165.00")],
            bill_header("$165.00", "(25.00)", "$0.00", "$140.00"),
            &[eob_row("10/13/2026", "99213", "$165.00", "$40.00")],
            eob_header("$165.00", "$100.00", "$40.00"),
        );
        let mut extra = case
            .records
            .iter()
            .find(|r| r.kind == RecordKind::BillHeader)
            .unwrap()
            .clone();
        extra.id = "bill:bill_header:1".into();
        case.records.push(extra);
        assert!(PaymentNotCredited.run(&case).is_empty());
        assert!(BillEobAmountMismatch.run(&case).is_empty());
    }

    #[test]
    fn run_checks_orders_by_severity() {
        let case = case_with(
            &[
                row("10/13/2026", "99213", 1, "$165.00"),
                row("10/13/2026", "36415", 1, "$15.00"),
            ],
            bill_header("$180.00", "(5.00)", "$0.00", "$175.00"),
            &[eob_row("10/13/2026", "99213", "$165.00", "$40.00")],
            eob_header("$165.00", "$100.00", "$40.00"),
        );
        let f = crate::checks::run_checks(&case);
        assert!(f.windows(2).all(|w| w[0].severity >= w[1].severity));
        assert!(rules(&f).contains(&"billed_not_on_eob"));
        assert!(f.iter().all(|x| !x.evidence.is_empty()));
    }
}
