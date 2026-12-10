//! Parsing printed money amounts.
//!
//! Bills print amounts in many shapes: `$1,234.56`, `1234.56`, `(45.00)`,
//! `-$45.00`, `45.00 CR`. Parentheses, a leading minus and a trailing `CR`
//! all mean a negative amount (a credit).

use std::sync::LazyLock;

use regex::Regex;
use rust_decimal::Decimal;

/// Parse one printed amount. Returns `None` for anything that is not money.
pub fn parse_money(printed: &str) -> Option<Decimal> {
    let mut s = printed.trim().to_string();
    if s.is_empty() {
        return None;
    }
    let mut negative = false;
    if let Some(rest) = s.strip_suffix("CR").or_else(|| s.strip_suffix("cr")) {
        negative = true;
        s = rest.trim().to_string();
    }
    if s.starts_with('(') && s.ends_with(')') {
        negative = true;
        s = s[1..s.len() - 1].trim().to_string();
    }
    if let Some(rest) = s.strip_prefix('-') {
        negative = !negative;
        s = rest.trim().to_string();
    }
    if let Some(rest) = s.strip_prefix('$') {
        s = rest.trim().to_string();
    }
    if let Some(rest) = s.strip_prefix('-') {
        negative = !negative;
        s = rest.trim().to_string();
    }
    if s.is_empty()
        || !s
            .chars()
            .all(|c| c.is_ascii_digit() || c == ',' || c == '.')
    {
        return None;
    }
    if s.chars().filter(|&c| c == '.').count() > 1 || !s.chars().next()?.is_ascii_digit() {
        return None;
    }
    // Commas must be thousands separators.
    let int_part = s.split('.').next().unwrap_or("");
    if int_part.contains(',') && !THOUSANDS.is_match(int_part) {
        return None;
    }
    let value: Decimal = s.replace(',', "").parse().ok()?;
    Some(if negative { -value } else { value })
}

static THOUSANDS: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^\d{1,3}(,\d{3})+$").expect("valid regex"));

static MONEY_TOKEN: LazyLock<Regex> = LazyLock::new(|| {
    // An amount with exactly two decimals, optionally signed, `$`-prefixed,
    // parenthesised or followed by CR. Requiring cents keeps dates, codes and
    // unit counts from being read as money.
    Regex::new(
        r"(?x)
        \(?-?(?:\$\s?)?-?(?:\d{1,3}(?:,\d{3})+|\d+)\.\d{2}\)?(?:\s?CR\b)?
        ",
    )
    .expect("valid regex")
});

/// Every money amount printed in `text`, as printed, in order.
pub fn printed_amounts(text: &str) -> Vec<&str> {
    MONEY_TOKEN
        .find_iter(text)
        .filter(|m| {
            // Reject matches glued to a preceding digit or to a following digit
            // (e.g. part of a longer number).
            let before = text[..m.start()].chars().next_back();
            let after = text[m.end()..].chars().next();
            !before.is_some_and(|c| c.is_ascii_digit() || c == '.')
                && !after.is_some_and(|c| c.is_ascii_digit())
        })
        .map(|m| m.as_str().trim())
        .collect()
}

/// Every money amount printed in `text`, in order. Signs are kept.
pub fn money_tokens(text: &str) -> Vec<Decimal> {
    printed_amounts(text)
        .into_iter()
        .filter_map(parse_money)
        .collect()
}

/// An amount field as a model filled it: `"$48.00"` stays; `"Plan paid 37.44"`
/// becomes `"37.44"` when it holds exactly one amount; anything else is kept
/// as is (and will fail verification).
pub fn amount_field(value: &str) -> String {
    if parse_money(value).is_some() {
        return value.trim().to_string();
    }
    match printed_amounts(value).as_slice() {
        [one] => (*one).to_string(),
        _ => value.trim().to_string(),
    }
}

/// Format an amount the way the app shows it to people: `$1,234.56`, `-$5.00`.
pub fn format_money(value: Decimal) -> String {
    let rounded = value.round_dp(2);
    let negative = rounded.is_sign_negative() && !rounded.is_zero();
    let s = format!("{:.2}", rounded.abs());
    let (int_part, frac) = s.split_once('.').unwrap_or((&s, "00"));
    let mut grouped = String::new();
    for (i, c) in int_part.chars().enumerate() {
        if i > 0 && (int_part.len() - i) % 3 == 0 {
            grouped.push(',');
        }
        grouped.push(c);
    }
    format!("{}${grouped}.{frac}", if negative { "-" } else { "" })
}

#[cfg(test)]
mod tests {
    use super::*;
    use rust_decimal_macros::dec;

    #[test]
    fn parses_common_printed_shapes() {
        assert_eq!(parse_money("$1,234.56"), Some(dec!(1234.56)));
        assert_eq!(parse_money("1234.56"), Some(dec!(1234.56)));
        assert_eq!(parse_money(" $48.00 "), Some(dec!(48.00)));
        assert_eq!(parse_money("0.00"), Some(dec!(0)));
        assert_eq!(parse_money("$45"), Some(dec!(45)));
    }

    #[test]
    fn credits_are_negative() {
        assert_eq!(parse_money("(45.00)"), Some(dec!(-45.00)));
        assert_eq!(parse_money("-$45.00"), Some(dec!(-45.00)));
        assert_eq!(parse_money("$-45.00"), Some(dec!(-45.00)));
        assert_eq!(parse_money("45.00 CR"), Some(dec!(-45.00)));
        assert_eq!(parse_money("($1,000.00)"), Some(dec!(-1000.00)));
    }

    #[test]
    fn rejects_non_money() {
        for s in [
            "",
            "abc",
            "10/13/2026",
            "1,2,3",
            "12,34.00",
            "1.2.3",
            "$",
            "CR",
        ] {
            assert_eq!(parse_money(s), None, "{s:?}");
        }
    }

    #[test]
    fn tokens_require_cents_and_skip_dates_and_codes() {
        let text =
            "10/13/2026 99213 Office visit 1 $165.00  85025 CBC 2 48.00 Adj (12.50) 1,048.00";
        assert_eq!(
            money_tokens(text),
            vec![dec!(165.00), dec!(48.00), dec!(-12.50), dec!(1048.00)]
        );
    }

    #[test]
    fn tokens_do_not_split_larger_numbers() {
        // "148.00" must not yield "48.00".
        assert_eq!(money_tokens("charge 148.00"), vec![dec!(148.00)]);
        assert_eq!(money_tokens("total $1,048.00"), vec![dec!(1048.00)]);
        assert_eq!(money_tokens("ref 12345.678"), Vec::<Decimal>::new());
    }

    #[test]
    fn amount_fields_lose_their_labels() {
        assert_eq!(amount_field("$48.00"), "$48.00");
        assert_eq!(amount_field("Claim total billed 78.00"), "78.00");
        assert_eq!(amount_field("Adjustments (31.20)"), "(31.20)");
        assert_eq!(
            amount_field("48.00 or 50.00"),
            "48.00 or 50.00",
            "ambiguous stays and won't verify"
        );
    }

    #[test]
    fn formats_for_display() {
        assert_eq!(format_money(dec!(1234.5)), "$1,234.50");
        assert_eq!(format_money(dec!(-5)), "-$5.00");
        assert_eq!(format_money(dec!(0)), "$0.00");
        assert_eq!(format_money(dec!(1000000)), "$1,000,000.00");
        assert_eq!(format_money(dec!(999.999)), "$1,000.00");
    }
}
