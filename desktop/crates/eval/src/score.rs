//! Compare what an investigation found with what was planted.

use std::collections::{BTreeMap, BTreeSet};

use serde::Serialize;

#[derive(Debug, Default, Clone, Serialize, PartialEq)]
pub struct RuleStats {
    pub tp: u32,
    pub fp: u32,
    pub fn_: u32,
}

impl RuleStats {
    pub fn precision(&self) -> Option<f64> {
        let d = self.tp + self.fp;
        (d > 0).then_some(self.tp as f64 / d as f64)
    }
    pub fn recall(&self) -> Option<f64> {
        let d = self.tp + self.fn_;
        (d > 0).then_some(self.tp as f64 / d as f64)
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct CaseResult {
    pub id: String,
    pub scenario: String,
    pub layout: String,
    pub expected: Vec<String>,
    pub found: Vec<String>,
    pub records: usize,
    pub verified: usize,
    pub unread_pages: usize,
    pub seconds: f64,
    pub error: Option<String>,
}

impl CaseResult {
    pub fn exact(&self) -> bool {
        self.error.is_none() && self.expected == self.found
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct Report {
    pub engine: String,
    pub cases: Vec<CaseResult>,
    pub rules: BTreeMap<String, RuleStats>,
}

impl Report {
    pub fn new(engine: String, cases: Vec<CaseResult>) -> Self {
        let mut rules: BTreeMap<String, RuleStats> = BTreeMap::new();
        // An errored case found nothing: its planted errors count as misses.
        for c in &cases {
            let exp: BTreeSet<&String> = c.expected.iter().collect();
            let got: BTreeSet<&String> = c.found.iter().collect();
            for r in exp.union(&got) {
                let s = rules.entry((*r).clone()).or_default();
                match (exp.contains(r), got.contains(r)) {
                    (true, true) => s.tp += 1,
                    (false, true) => s.fp += 1,
                    (true, false) => s.fn_ += 1,
                    (false, false) => {}
                }
            }
        }
        Report {
            engine,
            cases,
            rules,
        }
    }

    fn total(&self) -> RuleStats {
        self.rules
            .values()
            .fold(RuleStats::default(), |a, s| RuleStats {
                tp: a.tp + s.tp,
                fp: a.fp + s.fp,
                fn_: a.fn_ + s.fn_,
            })
    }

    /// Overall precision over all rules (1.0 when nothing was reported).
    pub fn precision(&self) -> f64 {
        self.total().precision().unwrap_or(1.0)
    }

    /// Overall recall over all rules (1.0 when nothing was planted).
    pub fn recall(&self) -> f64 {
        self.total().recall().unwrap_or(1.0)
    }

    pub fn errors(&self) -> usize {
        self.cases.iter().filter(|c| c.error.is_some()).count()
    }

    pub fn verified_rate(&self) -> f64 {
        let (v, r) = self
            .cases
            .iter()
            .fold((0, 0), |(v, r), c| (v + c.verified, r + c.records));
        if r == 0 { 0.0 } else { v as f64 / r as f64 }
    }

    pub fn markdown(&self) -> String {
        let pct = |x: Option<f64>| x.map_or("–".to_string(), |v| format!("{:.0}%", v * 100.0));
        let exact = self.cases.iter().filter(|c| c.exact()).count();
        let secs: f64 = self.cases.iter().map(|c| c.seconds).sum();
        let mut s = format!(
            "## Eval: {}\n\n{} cases · {} exactly right · {} errors · precision {} · recall {} · \
             {} of extracted items verified · {:.1}s per case\n\n| Rule | TP | FP | FN | Precision | Recall |\n|---|---|---|---|---|---|\n",
            self.engine,
            self.cases.len(),
            exact,
            self.errors(),
            pct(Some(self.precision())),
            pct(Some(self.recall())),
            pct(Some(self.verified_rate())),
            if self.cases.is_empty() {
                0.0
            } else {
                secs / self.cases.len() as f64
            },
        );
        for (rule, st) in &self.rules {
            s.push_str(&format!(
                "| {rule} | {} | {} | {} | {} | {} |\n",
                st.tp,
                st.fp,
                st.fn_,
                pct(st.precision()),
                pct(st.recall())
            ));
        }
        let misses: Vec<&CaseResult> = self.cases.iter().filter(|c| !c.exact()).collect();
        if !misses.is_empty() {
            s.push_str("\nCases not exactly right:\n\n");
            for c in misses {
                s.push_str(&format!(
                    "- {} ({}, {} layout): expected {:?}, found {:?}{}\n",
                    c.id,
                    c.scenario,
                    c.layout,
                    c.expected,
                    c.found,
                    c.error
                        .as_ref()
                        .map(|e| format!(", error: {e}"))
                        .unwrap_or_default()
                ));
            }
        }
        s
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn case(expected: &[&str], found: &[&str], error: Option<&str>) -> CaseResult {
        CaseResult {
            id: "c".into(),
            scenario: "s".into(),
            layout: "classic".into(),
            expected: expected.iter().map(|s| s.to_string()).collect(),
            found: found.iter().map(|s| s.to_string()).collect(),
            records: 4,
            verified: 3,
            unread_pages: 0,
            seconds: 1.0,
            error: error.map(Into::into),
        }
    }

    #[test]
    fn counts_tp_fp_fn_per_rule_and_errors_count_as_misses() {
        let r = Report::new(
            "x".into(),
            vec![
                case(&["dup"], &["dup"], None),
                case(&["dup"], &[], None),
                case(&[], &["totals"], None),
                case(&["dup"], &[], Some("boom")),
            ],
        );
        assert_eq!(
            r.rules["dup"],
            RuleStats {
                tp: 1,
                fp: 0,
                fn_: 2
            }
        );
        assert_eq!(
            r.rules["totals"],
            RuleStats {
                tp: 0,
                fp: 1,
                fn_: 0
            }
        );
        assert_eq!(r.precision(), 0.5);
        assert_eq!(r.recall(), 1.0 / 3.0);
        assert_eq!(r.errors(), 1);
        assert_eq!(r.verified_rate(), 0.75);
        let md = r.markdown();
        assert!(md.contains("| dup | 1 | 0 | 2 | 100% | 33% |"), "{md}");
        assert!(md.contains("error: boom"));
    }

    #[test]
    fn all_errors_is_not_a_perfect_score() {
        let r = Report::new("x".into(), vec![case(&["dup"], &[], Some("down"))]);
        assert_eq!(r.recall(), 0.0);
    }
}
