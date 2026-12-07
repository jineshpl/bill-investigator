//! A deterministic synthetic corpus: bills (and EOBs) with known errors
//! planted, printed in the samples' layout. Every name and number is made up.

use std::collections::BTreeSet;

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
    EobClean,
    EobBalanceTooHigh,
    EobMissingLine,
}

pub const SCENARIOS: [Scenario; 7] = [
    Scenario::Clean,
    Scenario::Duplicate,
    Scenario::WrongTotal,
    Scenario::TooManyUnits,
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
    /// (file name, text)
    pub files: Vec<(String, String)>,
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

struct Bill<'a> {
    clinic: &'a str,
    account: &'a str,
    date: &'a str,
    lines: &'a [Line],
    total: i64,
    adjustments: i64,
    payments: i64,
}

fn render_bill(b: &Bill) -> String {
    let mut s = format!(
        "{} (fictional)\nPATIENT STATEMENT\nPatient: Alex Sample          Account: {}\nStatement date: 12/01/2026\n\n",
        b.clinic, b.account
    );
    s.push_str(&format!(
        "{:<12}{:<10}{:<34}{:<7}{:>10}\n",
        "Date", "Code", "Description", "Units", "Charge"
    ));
    for l in b.lines {
        s.push_str(&format!(
            "{:<12}{:<10}{:<34}{:<7}{:>10}\n",
            b.date,
            l.code,
            l.desc,
            l.units,
            money(l.charge)
        ));
    }
    let balance = b.total - b.adjustments - b.payments;
    s.push_str(&format!(
        "\nTotal charges {}  Adjustments ({})  Payments {}  Balance due {}\n",
        money(b.total),
        plain(b.adjustments),
        money(b.payments),
        money(balance)
    ));
    s
}

struct EobLine {
    code: &'static str,
    billed: i64,
    allowed: i64,
    paid: i64,
    owed: i64,
}

fn render_eob(date: &str, claim: &str, lines: &[EobLine]) -> String {
    let mut s = format!(
        "SUMMIT HEALTH PLAN (fictional)\nEXPLANATION OF BENEFITS - THIS IS NOT A BILL\nMember: Alex Sample          Claim: {claim}\n\n"
    );
    s.push_str(&format!(
        "{:<12}{:<8}{:>10}{:>10}{:>11}{:>10}\n",
        "Date", "Code", "Billed", "Allowed", "Plan paid", "You owe"
    ));
    for l in lines {
        s.push_str(&format!(
            "{:<12}{:<8}{:>10}{:>10}{:>11}{:>10}\n",
            date,
            l.code,
            money(l.billed),
            money(l.allowed),
            money(l.paid),
            money(l.owed)
        ));
    }
    let sum = |f: fn(&EobLine) -> i64| lines.iter().map(f).sum::<i64>();
    s.push_str(&format!(
        "\nClaim totals: Billed {}  Plan paid {}  Your responsibility {}\n",
        money(sum(|l| l.billed)),
        money(sum(|l| l.paid)),
        money(sum(|l| l.owed))
    ));
    s
}

fn adjudicate(lines: &[Line]) -> Vec<EobLine> {
    lines
        .iter()
        .map(|l| {
            let allowed = l.charge * 6 / 10;
            let owed = allowed / 5;
            EobLine {
                code: l.code,
                billed: l.charge,
                allowed,
                paid: allowed - owed,
                owed,
            }
        })
        .collect()
}

/// Generate `n` cases, cycling through every scenario.
pub fn generate(n: usize, seed: u64) -> Vec<Case> {
    let mut rng = Rng::new(seed);
    (0..n)
        .map(|i| {
            let scenario = SCENARIOS[i % SCENARIOS.len()];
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
                | Scenario::TooManyUnits => {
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
                    files.push((
                        bill_name,
                        render_bill(&Bill {
                            clinic,
                            account: &account,
                            date: &date,
                            lines: &lines,
                            total,
                            adjustments: if scenario == Scenario::WrongTotal {
                                0
                            } else {
                                adjustments
                            },
                            payments: if scenario == Scenario::WrongTotal {
                                0
                            } else {
                                payments
                            },
                        }),
                    ));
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
                    files.push((
                        bill_name,
                        render_bill(&Bill {
                            clinic,
                            account: &account,
                            date: &date,
                            lines: &lines,
                            total,
                            adjustments,
                            payments,
                        }),
                    ));
                    files.push((
                        format!("case-{:03}-eob.txt", i + 1),
                        render_eob(&date, &format!("CLM-SAMPLE-E{:03}", i + 1), &eob),
                    ));
                }
            }
            Case {
                id: format!("case-{:03}", i + 1),
                scenario,
                files,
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
        let a = generate(14, 7);
        let b = generate(14, 7);
        assert_eq!(
            a.iter().map(|c| &c.files).collect::<Vec<_>>(),
            b.iter().map(|c| &c.files).collect::<Vec<_>>()
        );
        let seen: BTreeSet<_> = a.iter().map(|c| c.scenario).collect();
        assert_eq!(seen.len(), SCENARIOS.len());
        assert_ne!(generate(14, 8)[0].files, a[0].files, "seed matters");
    }
}
