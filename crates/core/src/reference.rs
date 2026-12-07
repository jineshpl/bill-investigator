//! A small, hand-built reference list of billing codes.
//!
//! Descriptions are written in our own words. `max_units_per_day` is a typical
//! daily maximum used only to suggest questions, not a payer rule.

use std::collections::HashMap;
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
    fn em_levels() {
        assert_eq!(em_level("99215"), Some(5));
        assert_eq!(em_level("99203"), Some(3));
        assert_eq!(em_level("85025"), None);
    }
}
