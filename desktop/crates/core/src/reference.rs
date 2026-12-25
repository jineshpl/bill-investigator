//! A small, hand-built reference list of billing codes.
//!
//! Descriptions are written in our own words. `max_units_per_day` is a typical
//! daily maximum used only to suggest questions, not a payer rule.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::LazyLock;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CodeInfo {
    pub code: String,
    pub code_type: String,
    pub description: String,
    pub max_units_per_day: Option<u32>,
}

const CSV: &str = include_str!("../data/codes.csv");

static CODES: LazyLock<HashMap<String, CodeInfo>> = LazyLock::new(|| {
    CSV.lines()
        .skip(1)
        .filter(|l| !l.trim().is_empty())
        .map(|l| {
            let cols: Vec<&str> = l.split(',').map(str::trim).collect();
            let info = CodeInfo {
                code: cols[0].to_ascii_uppercase(),
                code_type: cols.get(1).copied().unwrap_or_default().into(),
                description: cols.get(2).copied().unwrap_or_default().into(),
                max_units_per_day: cols.get(3).and_then(|m| m.parse().ok()),
            };
            (info.code.clone(), info)
        })
        .collect()
});

pub fn lookup(code: &str) -> Option<&'static CodeInfo> {
    CODES.get(&code.trim().to_ascii_uppercase())
}

/// Lab panels and the tests in each, by code. The lists are in CMS article MM11248 and
/// Medicare Claims Processing Manual chapter 16, section 90.2, except the general health
/// panel (80050), which Medicare doesn't use and insurers publish the same way.
static PANELS: LazyLock<BTreeMap<&'static str, BTreeSet<&'static str>>> = LazyLock::new(|| {
    include_str!("../data/panels.csv")
        .lines()
        .skip(1)
        .filter_map(|l| l.split_once(','))
        .map(|(panel, tests)| (panel, tests.split_whitespace().collect()))
        .collect()
});

/// The single tests in a panel, including those in a panel it contains.
fn panel_tests(code: &str) -> Option<BTreeSet<&'static str>> {
    let mut tests = BTreeSet::new();
    for test in PANELS.get(code)? {
        match panel_tests(test) {
            Some(inner) => tests.extend(inner),
            None => {
                tests.insert(*test);
            }
        }
    }
    Some(tests)
}

/// How many single tests are in a lab panel; `None` if the code isn't a panel we know.
pub fn panel_size(code: &str) -> Option<usize> {
    panel_tests(code).map(|t| t.len())
}

/// Whether everything `code` pays for is already in `panel`: it's one of the panel's
/// tests, or a smaller panel whose tests are all in it.
pub fn is_part_of_panel(code: &str, panel: &str) -> bool {
    let Some(tests) = panel_tests(panel) else {
        return false;
    };
    match panel_tests(code) {
        Some(inner) => inner.len() < tests.len() && inner.is_subset(&tests),
        None => tests.contains(code),
    }
}

/// Office/outpatient evaluation and management visit codes, in level order.
pub fn em_level(code: &str) -> Option<u8> {
    match code.trim() {
        "99202" | "99212" => Some(2),
        "99203" | "99213" => Some(3),
        "99204" | "99214" => Some(4),
        "99205" | "99215" => Some(5),
        "99211" => Some(1),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn table_loads_and_looks_up_case_insensitively() {
        assert!(CODES.len() >= 40);
        let cbc = lookup("85025").unwrap();
        assert_eq!(cbc.max_units_per_day, Some(1));
        assert_eq!(lookup("j1100").unwrap().max_units_per_day, Some(10));
        assert!(lookup("00000").is_none());
    }

    #[test]
    fn panels_contain_their_tests_and_smaller_panels() {
        assert_eq!(panel_size("80053"), Some(14));
        assert_eq!(panel_size("82947"), None);
        for (code, panel) in [
            ("82947", "80053"),
            ("84478", "80061"),
            ("80048", "80053"),
            ("80051", "80048"),
            ("80048", "80069"),
            ("80053", "80050"),
            ("82947", "80050"),
        ] {
            assert!(is_part_of_panel(code, panel), "{code} in {panel}");
            assert!(!is_part_of_panel(panel, code), "{panel} in {code}");
        }
        for (code, panel) in [
            ("83036", "80053"), // A1c is a different test from glucose
            ("82248", "80053"), // direct bilirubin is only in the liver panel
            ("80076", "80053"), // so the liver panel isn't covered either
            ("80047", "80048"), // ionized and total calcium differ
            ("80061", "80053"),
            ("80053", "80053"),
            ("82947", "99213"),
        ] {
            assert!(!is_part_of_panel(code, panel), "{code} in {panel}");
        }
    }

    #[test]
    fn every_panel_code_has_a_description() {
        for (panel, tests) in PANELS.iter() {
            for code in tests.iter().chain([panel]) {
                assert!(lookup(code).is_some(), "{code}");
            }
        }
    }

    #[test]
    fn em_levels() {
        assert_eq!(em_level("99215"), Some(5));
        assert_eq!(em_level("99203"), Some(3));
        assert_eq!(em_level("85025"), None);
    }
}
