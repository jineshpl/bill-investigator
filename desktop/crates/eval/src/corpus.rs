//! A deterministic synthetic corpus: bills (and EOBs) with known errors
//! planted, printed in the samples' layout. Every name and number is made up.

use std::collections::BTreeSet;

use serde_json::{Value, json};

/// Small xorshift PRNG: the same seed always gives the same corpus.
pub struct Rng(u64);

impl Rng {
    pub fn new(seed: u64) -> Self {
        Rng(seed.max(1))
    }
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }
    fn pick<'a, T>(&mut self, items: &'a [T]) -> &'a T {
        &items[self.below(items.len() as u64) as usize]
    }
}

/// Services the generator draws from: code, description, price per unit (cents).
const SERVICES: &[(&str, &str, i64)] = &[
    ("99213", "Office visit, established", 16_500),
    ("99214", "Office visit, moderate", 24_000),
    ("85025", "Complete blood count", 4_800),
    ("80053", "Metabolic panel", 9_500),
    ("36415", "Blood draw", 1_500),
    ("93000", "Electrocardiogram", 8_500),
    ("81001", "Urinalysis", 2_200),
    ("71046", "Chest x-ray, 2 views", 12_000),
    ("83036", "Hemoglobin A1c", 4_100),
    ("90686", "Flu vaccine", 3_900),
];

/// Tests that are part of the metabolic panel above.
const PANEL_TESTS: &[(&str, &str, i64)] = &[
    ("82947", "Glucose", 2_200),
    ("84132", "Potassium", 1_900),
    ("82565", "Creatinine", 2_400),
    ("80048", "Basic metabolic panel", 7_000),
];

const CLINICS: &[&str] = &[
    "PINE RIDGE CLINIC",
    "WILLOW CREEK MEDICAL",
    "CEDAR POINT HEALTH",
    "BLUE HARBOR PHYSICIANS",
    "OAK VALLEY FAMILY CARE",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Scenario {
    Clean,
    Duplicate,
    WrongTotal,
    TooManyUnits,
    UnevenPrice,
    PanelPart,
    EobClean,
    EobBalanceTooHigh,
    EobMissingLine,
}

pub const SCENARIOS: [Scenario; 9] = [
    Scenario::Clean,
    Scenario::Duplicate,
    Scenario::WrongTotal,
    Scenario::TooManyUnits,
    Scenario::UnevenPrice,
    Scenario::PanelPart,
    Scenario::EobClean,
    Scenario::EobBalanceTooHigh,
    Scenario::EobMissingLine,
];

impl Scenario {
    pub fn name(self) -> &'static str {
        match self {
            Scenario::Clean => "clean",
            Scenario::Duplicate => "duplicate",
            Scenario::WrongTotal => "wrong_total",
            Scenario::TooManyUnits => "too_many_units",
            Scenario::UnevenPrice => "uneven_price",
            Scenario::PanelPart => "panel_part",
            Scenario::EobClean => "eob_clean",
            Scenario::EobBalanceTooHigh => "eob_balance_too_high",
            Scenario::EobMissingLine => "eob_missing_line",
        }
    }

    /// The rules a perfect reader should report for this scenario.
    pub fn expected(self) -> BTreeSet<&'static str> {
        match self {
            Scenario::Clean | Scenario::EobClean => BTreeSet::new(),
            Scenario::Duplicate => ["duplicate_charge"].into(),
            Scenario::WrongTotal => ["totals_dont_add_up"].into(),
            Scenario::TooManyUnits => ["units_outlier"].into(),
            Scenario::UnevenPrice => ["uneven_unit_price"].into(),
            Scenario::PanelPart => ["panel_part_billed"].into(),
            Scenario::EobBalanceTooHigh => ["bill_eob_amount_mismatch"].into(),
            // The unbilled line also leaves the balance above what the EOB says is owed.
            Scenario::EobMissingLine => ["billed_not_on_eob", "bill_eob_amount_mismatch"].into(),
        }
    }
}

#[derive(Debug, Clone)]
pub struct Case {
    pub id: String,
    pub scenario: Scenario,
    pub layout: Layout,
    /// (file name, text)
    pub files: Vec<(String, String)>,
    /// For each file: its kind ("bill" or "eob"), a marker unique to it, and
    /// what a perfect reader would extract.
    pub truth: Vec<(&'static str, String, Value)>,
    pub expected: BTreeSet<&'static str>,
}

#[derive(Debug, Clone)]
struct Line {
    code: &'static str,
    desc: &'static str,
    units: u32,
    charge: i64,
}

/// `$1,234.56` from cents.
pub fn money(cents: i64) -> String {
    let neg = cents < 0;
    let c = cents.abs();
    let dollars = (c / 100).to_string();
    let mut grouped = String::new();
    for (i, ch) in dollars.chars().enumerate() {
        if i > 0 && (dollars.len() - i) % 3 == 0 {
            grouped.push(',');
        }
        grouped.push(ch);
    }
    format!("{}${grouped}.{:02}", if neg { "-" } else { "" }, c % 100)
}

fn plain(cents: i64) -> String {
    money(cents).trim_start_matches('$').to_string()
}

fn pick_lines(rng: &mut Rng, n: usize) -> Vec<Line> {
    let mut used = BTreeSet::new();
    let mut lines = vec![];
    while lines.len() < n {
        let &(code, desc, price) = rng.pick(SERVICES);
        if used.insert(code) {
            lines.push(Line {
                code,
                desc,
                units: 1,
                charge: price,
            });
        }
    }
    lines
}

/// How documents are printed. Real bills vary; the eval should too.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Layout {
    /// Date first, `$` amounts, a date on every EOB row.
    Classic,
    /// Code first, month-name dates, plain amounts, and an EOB that prints
    /// the service date once per claim.
    Modern,
}

/// Which layouts a corpus uses.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Layouts {
    Classic,
    Modern,
    /// Alternate every round of scenarios.
    Mixed,
}

impl Layouts {
    fn for_case(self, i: usize) -> Layout {
        match self {
            Layouts::Classic => Layout::Classic,
            Layouts::Modern => Layout::Modern,
            Layouts::Mixed if (i / SCENARIOS.len()) % 2 == 1 => Layout::Modern,
            Layouts::Mixed => Layout::Classic,
        }
    }
}

const MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];

/// `10/13/2026` → `Oct 13, 2026`.
fn month_date(numeric: &str) -> String {
    let parts: Vec<&str> = numeric.split('/').collect();
    let m: usize = parts[0].parse().expect("generated date");
    let d: u32 = parts[1].parse().expect("generated date");
    format!("{} {d}, {}", MONTHS[m - 1], parts[2])
}

/// One rendered document and what a perfect reader would extract from it.
pub struct Rendered {
    pub text: String,
    pub truth: Value,
}

struct Bill<'a> {
    clinic: &'a str,
    account: &'a str,
    date: &'a str,
    lines: &'a [Line],
    total: i64,
    adjustments: i64,
    payments: i64,
}

fn render_bill(b: &Bill, layout: Layout) -> Rendered {
    let balance = b.total - b.adjustments - b.payments;
    let mut rows = vec![];
    let mut truth_lines = vec![];
    let (head, totals, amounts) = match layout {
        Layout::Classic => {
            for l in b.lines {
                let row = format!(
                    "{:<12}{:<10}{:<34}{:<7}{:>10}",
                    b.date,
                    l.code,
                    l.desc,
                    l.units,
                    money(l.charge)
                );
                truth_lines.push(json!({"source_text": row.trim(), "date": b.date, "code": l.code, "modifiers": [],
                    "description": l.desc, "units": l.units, "charge": money(l.charge)}));
                rows.push(row);
            }
            (
                format!(
                    "{} (fictional)\nPATIENT STATEMENT\nPatient: Alex Sample          Account: {}\nStatement date: 12/01/2026\n\n{:<12}{:<10}{:<34}{:<7}{:>10}\n",
                    b.clinic, b.account, "Date", "Code", "Description", "Units", "Charge"
                ),
                format!(
                    "Total charges {}  Adjustments ({})  Payments {}  Balance due {}",
                    money(b.total),
                    plain(b.adjustments),
                    money(b.payments),
                    money(balance)
                ),
                (
                    money(b.total),
                    format!("({})", plain(b.adjustments)),
                    money(b.payments),
                    money(balance),
                ),
            )
        }
        Layout::Modern => {
            let date = month_date(b.date);
            for l in b.lines {
                let row = format!(
                    "{:<9}{:<16}{:<30}{:<5}{:>10}",
                    l.code,
                    date,
                    l.desc,
                    l.units,
                    plain(l.charge)
                );
                truth_lines.push(
                    json!({"source_text": row.trim(), "date": date, "code": l.code, "modifiers": [],
                    "description": l.desc, "units": l.units, "charge": plain(l.charge)}),
                );
                rows.push(row);
            }
            (
                format!(
                    "{} (fictional) - HEALTH SERVICES STATEMENT\nAccount number SAMPLE-{}     Statement date Dec 1, 2026\n\n{:<9}{:<16}{:<30}{:<5}{:>10}\n",
                    b.clinic,
                    b.account.trim_start_matches("SAMPLE-"),
                    "Service",
                    "Date of service",
                    "Description",
                    "Qty",
                    "Amount"
                ),
                format!(
                    "Total charges: {}   Adjustments: -{}   Payments: -{}   Amount due: {}",
                    plain(b.total),
                    plain(b.adjustments),
                    plain(b.payments),
                    plain(balance)
                ),
                (
                    plain(b.total),
                    format!("-{}", plain(b.adjustments)),
                    format!("-{}", plain(b.payments)),
                    plain(balance),
                ),
            )
        }
    };
    let text = format!("{head}{}\n\n{totals}\n", rows.join("\n"));
    let truth = json!({
        "lines": truth_lines,
        "is_itemized": true,
        "totals": {"source_text": totals, "account_or_claim": b.account, "total_charges": amounts.0,
                   "adjustments": amounts.1, "payments": amounts.2, "balance_due": amounts.3},
    });
    Rendered { text, truth }
}

struct EobLine {
    code: &'static str,
    desc: &'static str,
    billed: i64,
    allowed: i64,
    paid: i64,
    owed: i64,
}

fn render_eob(date: &str, claim: &str, lines: &[EobLine], layout: Layout) -> Rendered {
    let sum = |f: fn(&EobLine) -> i64| lines.iter().map(f).sum::<i64>();
    let (billed, paid, owed) = (sum(|l| l.billed), sum(|l| l.paid), sum(|l| l.owed));
    let mut rows = vec![];
    let mut truth_lines = vec![];
    let (head, totals, amounts) = match layout {
        Layout::Classic => {
            for l in lines {
                let row = format!(
                    "{:<12}{:<8}{:>10}{:>10}{:>11}{:>10}",
                    date,
                    l.code,
                    money(l.billed),
                    money(l.allowed),
                    money(l.paid),
                    money(l.owed)
                );
                truth_lines.push(json!({"source_text": row.trim(), "date": date, "code": l.code, "modifiers": [],
                    "charge": money(l.billed), "allowed": money(l.allowed), "plan_paid": money(l.paid),
                    "patient_responsibility": money(l.owed)}));
                rows.push(row);
            }
            (
                format!(
                    "SUMMIT HEALTH PLAN (fictional)\nEXPLANATION OF BENEFITS - THIS IS NOT A BILL\nMember: Alex Sample          Claim: {claim}\n\n{:<12}{:<8}{:>10}{:>10}{:>11}{:>10}\n",
                    "Date", "Code", "Billed", "Allowed", "Plan paid", "You owe"
                ),
                format!(
                    "Claim totals: Billed {}  Plan paid {}  Your responsibility {}",
                    money(billed),
                    money(paid),
                    money(owed)
                ),
                (money(billed), money(paid), money(owed)),
            )
        }
        Layout::Modern => {
            for l in lines {
                let row = format!(
                    "{:<8}{:<28}{:>10}{:>10}{:>10}{:>10}",
                    l.code,
                    l.desc,
                    plain(l.billed),
                    plain(l.allowed),
                    plain(l.paid),
                    plain(l.owed)
                );
                // The service date is printed once for the claim, not on the row.
                truth_lines.push(json!({"source_text": row.trim(), "date": null, "code": l.code, "modifiers": [],
                    "charge": plain(l.billed), "allowed": plain(l.allowed), "plan_paid": plain(l.paid),
                    "patient_responsibility": plain(l.owed)}));
                rows.push(row);
            }
            (
                format!(
                    "NORTHWIND HEALTH (fictional) - EXPLANATION OF BENEFITS\nThis is not a bill.\nClaim {claim}     Member Alex Sample     Service date: {}\n\n{:<8}{:<28}{:>10}{:>10}{:>10}{:>10}\n",
                    month_date(date),
                    "Code",
                    "Service",
                    "Billed",
                    "Allowed",
                    "Paid",
                    "You owe"
                ),
                format!(
                    "Claim total billed {}   Plan paid {}   You may owe {}",
                    plain(billed),
                    plain(paid),
                    plain(owed)
                ),
                (plain(billed), plain(paid), plain(owed)),
            )
        }
    };
    let text = format!("{head}{}\n\n{totals}\n", rows.join("\n"));
    let truth = json!({
        "lines": truth_lines,
        "totals": {"source_text": totals, "account_or_claim": claim, "total_charges": amounts.0,
                   "plan_paid": amounts.1, "patient_responsibility": amounts.2},
    });
    Rendered { text, truth }
}

fn adjudicate(lines: &[Line]) -> Vec<EobLine> {
    lines
        .iter()
        .map(|l| {
            let allowed = l.charge * 6 / 10;
            let owed = allowed / 5;
            EobLine {
                code: l.code,
                desc: l.desc,
                billed: l.charge,
                allowed,
                paid: allowed - owed,
                owed,
            }
        })
        .collect()
}

/// Generate `n` cases, cycling through every scenario.
pub fn generate(n: usize, seed: u64, layouts: Layouts) -> Vec<Case> {
    let mut rng = Rng::new(seed);
    (0..n)
        .map(|i| {
            let scenario = SCENARIOS[i % SCENARIOS.len()];
            let layout = layouts.for_case(i);
            let mut truth = vec![];
            let clinic = *rng.pick(CLINICS);
            let account = format!("SAMPLE-E{:03}", i + 1);
            let date = format!("{:02}/{:02}/2026", 1 + rng.below(11), 1 + rng.below(28));
            let n = 2 + rng.below(4) as usize;
            let mut lines = pick_lines(&mut rng, n);
            let mut files = vec![];
            let bill_name = format!("case-{:03}-bill.txt", i + 1);
            match scenario {
                Scenario::Clean
                | Scenario::Duplicate
                | Scenario::WrongTotal
                | Scenario::TooManyUnits
                | Scenario::UnevenPrice
                | Scenario::PanelPart => {
                    match scenario {
                        Scenario::Duplicate => {
                            let dup = lines[lines.len() - 1].clone();
                            lines.push(dup);
                        }
                        Scenario::TooManyUnits => lines.push(Line {
                            code: "96372",
                            desc: "Injection, muscle or skin",
                            units: 5 + rng.below(4) as u32,
                            charge: 0,
                        }),
                        Scenario::UnevenPrice => {
                            let mut again = lines[lines.len() - 1].clone();
                            again.charge += 1_000 * (1 + rng.below(5) as i64);
                            lines.push(again);
                        }
                        Scenario::PanelPart => {
                            lines.retain(|l| l.code != "80053");
                            for (code, desc, charge) in
                                [("80053", "Metabolic panel", 9_500), *rng.pick(PANEL_TESTS)]
                            {
                                lines.push(Line {
                                    code,
                                    desc,
                                    units: 1,
                                    charge,
                                });
                            }
                        }
                        _ => {}
                    }
                    for l in &mut lines {
                        if l.code == "96372" {
                            l.charge = 2_500 * l.units as i64;
                        }
                    }
                    let sum: i64 = lines.iter().map(|l| l.charge).sum();
                    let total = if scenario == Scenario::WrongTotal {
                        sum + 1_000 * (1 + rng.below(9) as i64)
                    } else {
                        sum
                    };
                    let adjustments = (sum / 10 / 100) * 100;
                    let payments = 5_000.min(sum - adjustments);
                    let wrong = scenario == Scenario::WrongTotal;
                    let r = render_bill(
                        &Bill {
                            clinic,
                            account: &account,
                            date: &date,
                            lines: &lines,
                            total,
                            adjustments: if wrong { 0 } else { adjustments },
                            payments: if wrong { 0 } else { payments },
                        },
                        layout,
                    );
                    files.push((bill_name, r.text));
                    truth.push(("bill", account.clone(), r.truth));
                }
                Scenario::EobClean | Scenario::EobBalanceTooHigh | Scenario::EobMissingLine => {
                    let covered = if scenario == Scenario::EobMissingLine {
                        &lines[..lines.len() - 1]
                    } else {
                        &lines[..]
                    };
                    let eob = adjudicate(covered);
                    let total: i64 = lines.iter().map(|l| l.charge).sum();
                    let adjustments: i64 = eob.iter().map(|e| e.billed - e.allowed).sum();
                    let mut payments: i64 = eob.iter().map(|e| e.paid).sum();
                    if scenario == Scenario::EobBalanceTooHigh {
                        // The provider hasn't applied part of the plan's payment.
                        payments -= ((adjustments.min(payments) / 2) / 100).max(1) * 100;
                    }
                    let r = render_bill(
                        &Bill {
                            clinic,
                            account: &account,
                            date: &date,
                            lines: &lines,
                            total,
                            adjustments,
                            payments,
                        },
                        layout,
                    );
                    files.push((bill_name, r.text));
                    truth.push(("bill", account.clone(), r.truth));
                    let claim = format!("CLM-SAMPLE-E{:03}", i + 1);
                    let r = render_eob(&date, &claim, &eob, layout);
                    files.push((format!("case-{:03}-eob.txt", i + 1), r.text));
                    truth.push(("eob", claim, r.truth));
                }
            }
            Case {
                id: format!("case-{:03}", i + 1),
                scenario,
                layout,
                files,
                truth,
                expected: scenario.expected(),
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn money_formats_cents() {
        assert_eq!(money(123_456), "$1,234.56");
        assert_eq!(money(500), "$5.00");
        assert_eq!(money(-1_500), "-$15.00");
    }

    #[test]
    fn generation_is_deterministic_and_covers_every_scenario() {
        let n = 2 * SCENARIOS.len();
        let a = generate(n, 7, Layouts::Mixed);
        let b = generate(n, 7, Layouts::Mixed);
        assert_eq!(
            a.iter().map(|c| &c.files).collect::<Vec<_>>(),
            b.iter().map(|c| &c.files).collect::<Vec<_>>()
        );
        let seen: BTreeSet<_> = a.iter().map(|c| c.scenario).collect();
        assert_eq!(seen.len(), SCENARIOS.len());
        assert_ne!(
            generate(n, 8, Layouts::Mixed)[0].files,
            a[0].files,
            "seed matters"
        );
        assert_eq!(a[0].layout, Layout::Classic);
        let second_round = &a[SCENARIOS.len()];
        assert_eq!(second_round.layout, Layout::Modern);
        assert!(second_round.files[0].1.contains("Account number SAMPLE-"));
    }
}
