//! Service dates as bills print them.

use std::sync::LazyLock;

use chrono::NaiveDate;
use regex::Regex;

const FORMATS: &[&str] = &[
    "%m/%d/%Y",
    "%m/%d/%y",
    "%Y-%m-%d",
    "%m-%d-%Y",
    "%m-%d-%y",
    "%b %d, %Y",
    "%B %d, %Y",
    "%b %d %Y",
    "%B %d %Y",
    "%d %b %Y",
    "%d %B %Y",
];

/// Parse a printed date in any of the formats bills commonly use.
pub fn parse_date(printed: &str) -> Option<NaiveDate> {
    let s = printed.trim().trim_end_matches([',', '.']);
    let s = s.split_whitespace().collect::<Vec<_>>().join(" ");
    FORMATS
        .iter()
        .filter_map(|f| NaiveDate::parse_from_str(&s, f).ok())
        .find(|d| (1900..=2100).contains(&chrono::Datelike::year(d)))
}

static DATE_LIKE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?ix)
        \b\d{1,4}[/-]\d{1,2}[/-]\d{1,4}\b
        | \b(?:jan|feb|mar|apr|may|jun|jul|aug|sep|sept|oct|nov|dec)[a-z]*\.?\s+\d{1,2},?\s+\d{4}\b
        | \b\d{1,2}\s+(?:jan|feb|mar|apr|may|jun|jul|aug|sep|sept|oct|nov|dec)[a-z]*\.?\s+\d{4}\b
        ",
    )
    .expect("valid regex")
});

/// Every date printed in `text`.
pub fn dates_in(text: &str) -> Vec<NaiveDate> {
    DATE_LIKE
        .find_iter(text)
        .filter_map(|m| parse_date(&m.as_str().replace('.', "")))
        .collect()
}

/// Every date printed in `text`, as printed and as parsed.
pub fn printed_dates(text: &str) -> Vec<(String, NaiveDate)> {
    DATE_LIKE
        .find_iter(text)
        .filter_map(|m| {
            Some((
                m.as_str().to_string(),
                parse_date(&m.as_str().replace('.', ""))?,
            ))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d(y: i32, m: u32, day: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(y, m, day).unwrap()
    }

    #[test]
    fn parses_numeric_and_month_name_formats() {
        for s in [
            "10/13/2026",
            "10/13/26",
            "2026-10-13",
            "10-13-2026",
            "Oct 13, 2026",
            "October 13, 2026",
            "13 Oct 2026",
        ] {
            assert_eq!(parse_date(s), Some(d(2026, 10, 13)), "{s}");
        }
        assert_eq!(parse_date("13/10/2026"), None);
        assert_eq!(parse_date("hello"), None);
    }

    #[test]
    fn finds_dates_in_text() {
        let text = "DOS 10/13/2026 99213 ... seen Oct. 14, 2026 and 2026-10-15; code 85025";
        assert_eq!(
            dates_in(text),
            vec![d(2026, 10, 13), d(2026, 10, 14), d(2026, 10, 15)]
        );
    }
}
