//! The grounding verifier.
//!
//! A record counts only if the text it quotes is found on the page it cites,
//! and the values that drive findings are printed in that stretch of the page.
//! Values are read from the *page*, never from the model's quote, so a misread
//! amount, code, date or unit count cannot verify itself.

use std::ops::Range;

use rust_decimal::Decimal;

use crate::dates::{dates_in, parse_date};
use crate::model::{Case, Document, Record, RecordData, RecordKind, Verification};
use crate::money::{money_tokens, parse_money};

/// Minimum similarity (0–1) for a fuzzy match of the quote against the page.
pub const MATCH_THRESHOLD: f64 = 0.9;

/// Collapse runs of whitespace to single spaces.
pub fn normalize(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// [`normalize`], plus for each byte of the result the byte offset in `s` it came from.
fn normalize_with_map(s: &str) -> (String, Vec<usize>) {
    let mut out = String::with_capacity(s.len());
    let mut map = Vec::with_capacity(s.len());
    for (start, word) in s
        .split_whitespace()
        .map(|w| (w.as_ptr() as usize - s.as_ptr() as usize, w))
    {
        if !out.is_empty() {
            out.push(' ');
            map.push(start);
        }
        out.push_str(word);
        map.extend(start..start + word.len());
    }
    (out, map)
}

/// The end (exclusive) of the character containing byte `last` of `text`.
fn original_end(text: &str, mut last: usize) -> usize {
    while !text.is_char_boundary(last) {
        last -= 1;
    }
    last + text[last..].chars().next().map_or(1, char::len_utf8)
}

/// Where `snippet` appears in `page_text` (the original, unnormalized text),
/// as a byte range, for highlighting. Same matching as the verifier.
pub fn locate(page_text: &str, snippet: &str) -> Option<Range<usize>> {
    let (norm, map) = normalize_with_map(page_text);
    let w = find_windows(&norm, snippet).into_iter().next()?;
    if w.is_empty() {
        return None;
    }
    let start = map[w.start];
    let end = original_end(page_text, map[w.end - 1]);
    Some(start..end)
}

/// Each place `snippet` appears on the page, widened to the whole printed
/// line(s) it sits on: the byte range in the original `page_text` and that
/// stretch, normalized. A record's facts must all be printed on those lines,
/// so a quote that leaves out part of its row still verifies against the row,
/// and nothing can verify against text elsewhere on the page.
pub fn line_windows(page_text: &str, snippet: &str) -> Vec<(Range<usize>, String)> {
    let (norm, map) = normalize_with_map(page_text);
    let mut out: Vec<(Range<usize>, String)> = vec![];
    for w in find_windows(&norm, snippet) {
        if w.is_empty() {
            continue;
        }
        let start = map[w.start];
        let end = original_end(page_text, map[w.end - 1]);
        let line_start = page_text[..start].rfind('\n').map_or(0, |i| i + 1);
        let line_end = page_text[end..]
            .find('\n')
            .map_or(page_text.len(), |i| end + i);
        let range = line_start..line_end;
        if !out.iter().any(|(r, _)| *r == range) {
            out.push((range.clone(), normalize(&page_text[range])));
        }
    }
    out
}

/// Widen a byte range of `text` so it starts and ends on whitespace boundaries.
fn widen(text: &str, range: Range<usize>) -> Range<usize> {
    let start = text[..range.start].rfind(' ').map_or(0, |i| i + 1);
    let end = text[range.end..]
        .find(' ')
        .map_or(text.len(), |i| range.end + i);
    start..end
}

/// Every place `snippet` appears in `page_norm` (already normalized), as
/// token-aligned byte ranges. Exact case-insensitive matches first; if there
/// are none, the single best fuzzy match at or above [`MATCH_THRESHOLD`].
pub fn find_windows(page_norm: &str, snippet: &str) -> Vec<Range<usize>> {
    let snip = normalize(snippet).to_ascii_lowercase();
    if snip.is_empty() {
        return Vec::new();
    }
    let hay = page_norm.to_ascii_lowercase();
    let exact: Vec<Range<usize>> = hay
        .match_indices(&snip)
        .map(|(i, m)| widen(page_norm, i..i + m.len()))
        .collect();
    if !exact.is_empty() {
        return exact;
    }
    fuzzy_matches(&hay, &snip)
        .into_iter()
        .map(|r| widen(page_norm, r))
        .collect()
}

/// Every separate place `snip` matches `hay` at or above [`MATCH_THRESHOLD`],
/// best first. Two identical printed rows are two matches.
fn fuzzy_matches(hay: &str, snip: &str) -> Vec<Range<usize>> {
    let snip_chars = snip.chars().count();
    let starts = std::iter::once(0).chain(hay.match_indices(' ').map(|(i, _)| i + 1));
    let mut found: Vec<(f64, Range<usize>)> = vec![];
    for start in starts {
        if start >= hay.len() {
            break;
        }
        // Try windows a little shorter and longer than the quote, ending on a
        // character boundary.
        for len in [snip_chars.saturating_sub(2), snip_chars, snip_chars + 2] {
            let end = hay[start..]
                .char_indices()
                .nth(len)
                .map_or(hay.len(), |(i, _)| start + i);
            let score = strsim::normalized_levenshtein(&hay[start..end], snip);
            if score >= MATCH_THRESHOLD {
                found.push((score, start..end));
            }
        }
    }
    // Best first, then keep only matches that don't overlap a better one.
    found.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.start.cmp(&b.1.start)));
    let mut kept: Vec<Range<usize>> = vec![];
    for (_, r) in found {
        if kept.iter().all(|k| r.end <= k.start || r.start >= k.end) {
            kept.push(r);
        }
    }
    kept
}

/// Why `record` does not hold up in `window` (a stretch of page text), or `None` if it does.
pub fn window_problem(record: &Record, window: &str) -> Option<String> {
    // Amounts: every printed amount must be among the amounts printed in the window.
    // Credits are compared by size: a printed "(45.00)" may be extracted as "45.00".
    let present: Vec<Decimal> = money_tokens(window).iter().map(|d| d.abs()).collect();
    for printed in record.printed_amounts() {
        match parse_money(printed) {
            None => return Some(format!("amount {printed:?} is not a money value")),
            Some(v) if !present.contains(&v.abs()) => {
                return Some(format!("amount {printed} is not printed there"));
            }
            Some(_) => {}
        }
    }
    let RecordData::Line(line) = &record.data else {
        return None;
    };
    let tokens: Vec<String> = window
        .split(|c: char| !c.is_ascii_alphanumeric() && c != '.')
        .map(|t| t.trim_end_matches('.').to_ascii_uppercase())
        .filter(|t| !t.is_empty())
        .collect();
    if line.code.is_none() && line.date.is_none() {
        return Some("line has neither a code nor a date".into());
    }
    if let Some(code) = &line.code {
        let code = code.trim().to_ascii_uppercase();
        if !tokens.contains(&code) {
            return Some(format!("code {code} is not printed there"));
        }
    }
    for m in &line.modifiers {
        let m = m.trim().to_ascii_uppercase();
        if !tokens.contains(&m) {
            return Some(format!("modifier {m} is not printed there"));
        }
    }
    if let Some(date) = &line.date {
        let Some(date) = parse_date(date) else {
            return Some(format!("date {date:?} could not be read"));
        };
        if !dates_in(window).contains(&date) {
            return Some(format!("date {date} is not printed there"));
        }
    }
    if let Some(units) = line.units {
        // Whitespace tokens, so the "10" in "10/13/2026" is not a unit count.
        // "1" and "1.00" both count; "$1.00" (money) does not.
        let printed = window
            .split_whitespace()
            .map(|t| {
                t.trim_end_matches([',', ';'])
                    .trim_start_matches(['x', 'X'])
            })
            .any(|t| {
                t.parse::<Decimal>()
                    .is_ok_and(|v| v == Decimal::from(units))
            });
        if !printed {
            return Some(format!("units {units} are not printed there"));
        }
    }
    None
}

/// Check one record against its document.
pub fn verify_record(record: &Record, doc: &Document) -> Verification {
    let Some(page) = doc.page(record.source.page) else {
        return Verification::Unverified(format!("page {} does not exist", record.source.page));
    };
    let windows = line_windows(&page.text, &record.source.source_text);
    if windows.is_empty() {
        return Verification::Unverified("the quoted text is not on the page".into());
    }
    let mut last_problem = String::new();
    for (_, text) in windows {
        match window_problem(record, &text) {
            None => return Verification::Verified,
            Some(p) => last_problem = p,
        }
    }
    Verification::Unverified(last_problem)
}

/// Verify every record in the case in place.
pub fn verify_case(case: &mut Case) {
    for i in 0..case.records.len() {
        let doc_id = case.records[i].source.doc_id.clone();
        let v = match case.document(&doc_id) {
            Some(doc) => verify_record(&case.records[i], doc),
            None => Verification::Unverified(format!("document {doc_id} is not loaded")),
        };
        case.records[i].verification = v;
        drop_invented_modifiers(case, i);
        take_charge_from_row(case, i);
        fill_totals_from_labels(case, i);
        fill_date_from_row(case, i);
    }
}

/// Models sometimes add a modifier the page doesn't print. If that is the
/// only thing wrong, and the printed row shows no modifier at all, the
/// invented modifier is removed (a claim the page doesn't support) and the
/// record is verified again. A row that prints a different modifier stays
/// unverified.
fn drop_invented_modifiers(case: &mut Case, i: usize) {
    let r = &case.records[i];
    let Verification::Unverified(why) = &r.verification else {
        return;
    };
    if !why.starts_with("modifier ") || r.line().is_none_or(|l| l.modifiers.is_empty()) {
        return;
    }
    let Some(doc) = case.document(r.doc_id()) else {
        return;
    };
    let Some(page) = doc.page(r.source.page) else {
        return;
    };
    let code = r
        .line()
        .and_then(|l| l.code.clone())
        .unwrap_or_default()
        .to_ascii_uppercase();
    let row_has_modifier =
        line_windows(&page.text, &r.source.source_text)
            .iter()
            .any(|(_, text)| {
                text.to_ascii_uppercase()
                    .match_indices(&format!("{code}-"))
                    .any(|(at, m)| {
                        let rest = &text[at + m.len()..];
                        rest.len() >= 2 && rest[..2].chars().all(|c| c.is_ascii_alphanumeric())
                    })
            });
    if row_has_modifier {
        return;
    }
    let mut fixed = case.records[i].clone();
    if let RecordData::Line(l) = &mut fixed.data {
        l.modifiers.clear();
    }
    let v = verify_record(&fixed, doc);
    if v == Verification::Verified {
        fixed.verification = v;
        case.records[i] = fixed;
    }
}

/// A bill line whose only problem is its charge, quoting a row that prints
/// exactly one amount, takes that amount as its charge: on a bill row with a
/// single amount, that amount is the charge. Rows with several amounts (like
/// EOB rows) are never guessed at.
fn take_charge_from_row(case: &mut Case, i: usize) {
    let r = &case.records[i];
    let Verification::Unverified(why) = &r.verification else {
        return;
    };
    if r.kind != RecordKind::BillLine || !why.starts_with("amount ") {
        return;
    }
    let Some(line) = r.line() else { return };
    if line.charge.is_none() || line.printed_amounts().len() != 1 {
        return;
    }
    let Some(doc) = case.document(r.doc_id()) else {
        return;
    };
    let Some(page) = doc.page(r.source.page) else {
        return;
    };
    let windows = line_windows(&page.text, &r.source.source_text);
    let [(_, text)] = windows.as_slice() else {
        return;
    };
    let amounts = crate::money::printed_amounts(text);
    let [amount] = amounts.as_slice() else {
        return;
    };
    let mut fixed = r.clone();
    if let RecordData::Line(l) = &mut fixed.data {
        l.charge = Some((*amount).to_string());
    }
    let v = verify_record(&fixed, doc);
    if v == Verification::Verified {
        fixed.verification = v;
        case.records[i] = fixed;
    }
}

/// Labels that introduce each totals amount on bills and EOBs, longest first.
const TOTALS_LABELS: &[(&str, &[&str])] = &[
    (
        "total_charges",
        &[
            "claim total billed",
            "total charges",
            "total billed",
            "billed",
        ],
    ),
    ("adjustments", &["adjustments", "adjustment"]),
    ("payments", &["payments", "payment"]),
    ("balance_due", &["balance due", "amount due"]),
    ("plan_paid", &["plan paid", "paid by plan"]),
    (
        "patient_responsibility",
        &[
            "your responsibility",
            "patient responsibility",
            "you may owe",
            "you owe",
        ],
    ),
];

/// The amount printed right after `label` in `text` (case-insensitive).
fn labelled_amount<'a>(text: &'a str, label: &str) -> Option<&'a str> {
    let lower = text.to_ascii_lowercase();
    let at = lower.find(label)? + label.len();
    let rest = text[at..].trim_start_matches([':', ' ']);
    let amounts = crate::money::printed_amounts(rest);
    let first = *amounts.first()?;
    // The amount must come straight after the label, not further along.
    rest.trim_start()
        .starts_with(first.chars().next()?)
        .then_some(first)
}

/// A verified totals block whose amounts the model left empty takes the
/// amounts its printed labels show ("Total charges: 430.00"). Read from the
/// page; fields the model filled are never changed.
fn fill_totals_from_labels(case: &mut Case, i: usize) {
    let r = &case.records[i];
    if !r.is_verified() || r.header().is_none() {
        return;
    }
    let Some(page) = case
        .document(r.doc_id())
        .and_then(|d| d.page(r.source.page))
    else {
        return;
    };
    let Some((_, text)) = line_windows(&page.text, &r.source.source_text)
        .into_iter()
        .next()
    else {
        return;
    };
    let kind = r.kind;
    let RecordData::Header(h) = &mut case.records[i].data else {
        return;
    };
    for (field, labels) in TOTALS_LABELS {
        let slot = match *field {
            "total_charges" => &mut h.total_charges,
            "adjustments" if kind == RecordKind::BillHeader => &mut h.adjustments,
            "payments" if kind == RecordKind::BillHeader => &mut h.payments,
            "balance_due" if kind == RecordKind::BillHeader => &mut h.balance_due,
            "plan_paid" if kind == RecordKind::EobHeader => &mut h.plan_paid,
            "patient_responsibility" if kind == RecordKind::EobHeader => {
                &mut h.patient_responsibility
            }
            _ => continue,
        };
        if slot.is_none()
            && let Some(amount) = labels.iter().find_map(|l| labelled_amount(&text, l))
        {
            *slot = Some(amount.to_string());
        }
    }
}

/// A verified line with no date takes the date its printed row shows, when
/// the row shows exactly one. Read from the page, never guessed: models often
/// leave the date out of a row they otherwise read correctly.
fn fill_date_from_row(case: &mut Case, i: usize) {
    let r = &case.records[i];
    if !r.is_verified() || r.line().is_none_or(|l| l.date.is_some()) {
        return;
    }
    let Some(page) = case
        .document(r.doc_id())
        .and_then(|d| d.page(r.source.page))
    else {
        return;
    };
    let date = line_windows(&page.text, &r.source.source_text)
        .into_iter()
        .find(|(_, text)| window_problem(r, text).is_none())
        .and_then(|(_, text)| {
            let mut found = crate::dates::printed_dates(&text);
            found.dedup_by(|a, b| a.1 == b.1);
            (found.len() == 1).then(|| found.remove(0).0)
        });
    if let Some(date) = date
        && let RecordData::Line(l) = &mut case.records[i].data
    {
        l.date = Some(date);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{DocKind, HeaderData, LineData, Page, RecordKind, SourceRef};

    const PAGE: &str = "CITY CLINIC   Statement\n\
        Date        Code   Description          Units  Charge\n\
        10/13/2026  99213  Office visit         1      $165.00\n\
        10/13/2026  85025  Blood count (CBC)    1      $48.00\n\
        10/13/2026  73560-RT Knee x-ray         1      $210.00\n\
        Total charges  $423.00   Adjustments (50.00)   Balance due $373.00\n";

    fn doc() -> Document {
        Document {
            unread_pages: vec![],
            id: "bill".into(),
            name: "bill.txt".into(),
            kind: DocKind::Bill,
            pages: vec![Page {
                number: 1,
                text: PAGE.into(),
            }],
        }
    }

    fn line(snippet: &str, data: LineData) -> Record {
        Record::new(
            RecordKind::BillLine,
            0,
            SourceRef {
                doc_id: "bill".into(),
                page: 1,
                source_text: snippet.into(),
            },
            RecordData::Line(data),
        )
    }

    fn cbc(charge: &str) -> LineData {
        LineData {
            date: Some("10/13/2026".into()),
            code: Some("85025".into()),
            units: Some(1),
            charge: Some(charge.into()),
            ..Default::default()
        }
    }

    const CBC_ROW: &str = "10/13/2026  85025  Blood count (CBC)    1      $48.00";

    #[test]
    fn correct_line_verifies() {
        assert_eq!(
            verify_record(&line(CBC_ROW, cbc("$48.00")), &doc()),
            Verification::Verified
        );
    }

    #[test]
    fn whitespace_and_case_differences_still_verify() {
        let r = line("10/13/2026 85025 BLOOD COUNT (cbc) 1 $48.00", cbc("48.00"));
        assert_eq!(verify_record(&r, &doc()), Verification::Verified);
    }

    #[test]
    fn small_ocr_differences_in_the_quote_still_verify() {
        let r = line("10/13/2026 85025 Blood cuont (CBC) 1 $48.00", cbc("$48.00"));
        assert_eq!(verify_record(&r, &doc()), Verification::Verified);
    }

    #[test]
    fn misread_amount_does_not_verify_even_when_quote_agrees() {
        for wrong in ["$98.00", "$148.00", "$1,048.00"] {
            let quote = CBC_ROW.replace("$48.00", wrong);
            let r = line(&quote, cbc(wrong));
            assert!(
                matches!(verify_record(&r, &doc()), Verification::Unverified(_)),
                "{wrong} verified"
            );
        }
    }

    #[test]
    fn partial_amount_inside_a_larger_number_does_not_verify() {
        // The quote "48.00" occurs inside nothing else here, but "65.00" occurs inside "$165.00".
        let r = line(
            "99213 Office visit 1 $165.00",
            LineData {
                code: Some("99213".into()),
                charge: Some("65.00".into()),
                ..Default::default()
            },
        );
        assert!(matches!(
            verify_record(&r, &doc()),
            Verification::Unverified(_)
        ));
    }

    #[test]
    fn line_code_date_units_and_modifiers_are_checked_on_the_page() {
        let mut wrong_code = cbc("$48.00");
        wrong_code.code = Some("36415".into());
        let mut wrong_date = cbc("$48.00");
        wrong_date.date = Some("10/14/2026".into());
        let mut wrong_units = cbc("$48.00");
        wrong_units.units = Some(3);
        for data in [wrong_code, wrong_date, wrong_units] {
            let r = line(CBC_ROW, data);
            assert!(matches!(
                verify_record(&r, &doc()),
                Verification::Unverified(_)
            ));
        }
        let xray = LineData {
            date: Some("Oct 13, 2026".into()),
            code: Some("73560".into()),
            modifiers: vec!["RT".into()],
            units: Some(1),
            charge: Some("$210.00".into()),
            ..Default::default()
        };
        let row = "10/13/2026  73560-RT Knee x-ray         1      $210.00";
        assert_eq!(
            verify_record(&line(row, xray.clone()), &doc()),
            Verification::Verified
        );
        let mut lt = xray;
        lt.modifiers = vec!["LT".into()];
        assert!(matches!(
            verify_record(&line(row, lt), &doc()),
            Verification::Unverified(_)
        ));
    }

    #[test]
    fn line_without_code_or_date_does_not_verify() {
        let data = LineData {
            charge: Some("$48.00".into()),
            ..Default::default()
        };
        assert!(matches!(
            verify_record(&line(CBC_ROW, data), &doc()),
            Verification::Unverified(_)
        ));
        let dated = LineData {
            date: Some("10/13/2026".into()),
            charge: Some("$48.00".into()),
            ..Default::default()
        };
        assert_eq!(
            verify_record(&line(CBC_ROW, dated), &doc()),
            Verification::Verified
        );
    }

    #[test]
    fn partial_quote_verifies_only_against_its_own_printed_row() {
        // The model left the date out of its quote: the row still prints it.
        let r = line("85025  Blood count (CBC)    1      $48.00", cbc("$48.00"));
        assert_eq!(verify_record(&r, &doc()), Verification::Verified);
        // A bare amount is checked against the row it sits on: a code from
        // another row doesn't verify.
        let mut other = cbc("$48.00");
        other.code = Some("99213".into());
        assert!(matches!(
            verify_record(&line("$48.00", other), &doc()),
            Verification::Unverified(_)
        ));
    }

    #[test]
    fn missing_quote_and_missing_page_do_not_verify() {
        let r = line("10/13/2026 80053 Metabolic panel 1 $95.00", cbc("$95.00"));
        assert!(matches!(
            verify_record(&r, &doc()),
            Verification::Unverified(_)
        ));
        let mut r = line(CBC_ROW, cbc("$48.00"));
        r.source.page = 2;
        assert!(matches!(
            verify_record(&r, &doc()),
            Verification::Unverified(_)
        ));
        let r = line("   ", cbc("$48.00"));
        assert!(matches!(
            verify_record(&r, &doc()),
            Verification::Unverified(_)
        ));
    }

    #[test]
    fn header_amounts_checked_including_credits() {
        let header = |adj: &str| {
            Record::new(
                RecordKind::BillHeader,
                0,
                SourceRef {
                    doc_id: "bill".into(),
                    page: 1,
                    source_text: "Total charges $423.00 Adjustments (50.00) Balance due $373.00"
                        .into(),
                },
                RecordData::Header(HeaderData {
                    total_charges: Some("$423.00".into()),
                    adjustments: Some(adj.into()),
                    balance_due: Some("$373.00".into()),
                    ..Default::default()
                }),
            )
        };
        assert_eq!(
            verify_record(&header("50.00"), &doc()),
            Verification::Verified
        );
        assert_eq!(
            verify_record(&header("(50.00)"), &doc()),
            Verification::Verified
        );
        assert!(matches!(
            verify_record(&header("$55.00"), &doc()),
            Verification::Unverified(_)
        ));
    }

    #[test]
    fn units_printed_with_decimals_verify() {
        let page = "10/13/2026 85025 CBC 1.00 $48.00";
        let d = Document {
            unread_pages: vec![],
            pages: vec![Page {
                number: 1,
                text: page.into(),
            }],
            ..doc()
        };
        assert_eq!(
            verify_record(&line(page, cbc("$48.00")), &d),
            Verification::Verified
        );
    }

    #[test]
    fn locate_maps_back_to_the_original_layout() {
        let r = locate(PAGE, "10/13/2026 85025 Blood count (CBC) 1 $48.00").unwrap();
        assert_eq!(&PAGE[r], CBC_ROW);
        let r = locate("a  b\n  café  $5.00 x", "cafe $5.00").unwrap();
        assert_eq!(&"a  b\n  café  $5.00 x"[r], "café  $5.00");
        assert!(locate(PAGE, "nothing like it at all here").is_none());
        assert!(locate(PAGE, "  ").is_none());
    }

    #[test]
    fn missing_date_is_read_from_the_verified_row() {
        let mut undated = cbc("$48.00");
        undated.date = None;
        let mut case = Case {
            documents: vec![doc()],
            records: vec![line(CBC_ROW, undated.clone())],
            findings: vec![],
        };
        verify_case(&mut case);
        assert!(case.records[0].is_verified());
        assert_eq!(
            case.records[0].line().unwrap().date.as_deref(),
            Some("10/13/2026")
        );
        // A row printing two different dates is ambiguous: left empty.
        let two = "10/13/2026 10/14/2026 85025 CBC 1 $48.00";
        let mut case = Case {
            documents: vec![Document {
                pages: vec![Page {
                    number: 1,
                    text: two.into(),
                }],
                ..doc()
            }],
            records: vec![line(two, undated)],
            findings: vec![],
        };
        verify_case(&mut case);
        assert_eq!(case.records[0].line().unwrap().date, None);
    }

    #[test]
    fn fuzzy_matching_finds_every_identical_row() {
        let page = "Service Date Description Qty Amount\n\
                    99214  Feb 24, 2026  Office visit  1  240.00\n\
                    99214  Feb 24, 2026  Office visit  1  240.00\n\
                    36415  Feb 24, 2026  Blood draw    1   15.00";
        // The quote adds a "$" the page doesn't print, so only fuzzy matching applies.
        let w = find_windows(
            &normalize(page),
            "99214  Feb 24, 2026  Office visit  1  $240.00",
        );
        assert_eq!(w.len(), 2, "{w:?}");
        assert_eq!(
            line_windows(page, "99214 Feb 24, 2026 Office visit 1 $240.00").len(),
            2
        );
    }

    #[test]
    fn invented_modifier_is_dropped_but_a_different_printed_one_is_not() {
        let mut invented = cbc("$48.00");
        invented.modifiers = vec!["RT".into()];
        let mut case = Case {
            documents: vec![doc()],
            records: vec![line(CBC_ROW, invented)],
            findings: vec![],
        };
        verify_case(&mut case);
        assert!(case.records[0].is_verified());
        assert!(case.records[0].line().unwrap().modifiers.is_empty());

        let xray_row = "10/13/2026  73560-RT Knee x-ray         1      $210.00";
        let lt = LineData {
            date: Some("10/13/2026".into()),
            code: Some("73560".into()),
            modifiers: vec!["LT".into()],
            units: Some(1),
            charge: Some("$210.00".into()),
            ..Default::default()
        };
        let mut case = Case {
            documents: vec![doc()],
            records: vec![line(xray_row, lt)],
            findings: vec![],
        };
        verify_case(&mut case);
        assert!(
            matches!(case.records[0].verification, Verification::Unverified(_)),
            "RT printed, LT claimed"
        );
        assert_eq!(case.records[0].line().unwrap().modifiers, vec!["LT"]);
    }

    #[test]
    fn wrong_charge_is_taken_from_a_single_amount_row_only() {
        let mut case = Case {
            documents: vec![doc()],
            records: vec![line(CBC_ROW, cbc("$240.00"))],
            findings: vec![],
        };
        verify_case(&mut case);
        assert!(case.records[0].is_verified());
        assert_eq!(
            case.records[0].line().unwrap().charge.as_deref(),
            Some("$48.00")
        );
        // A row with two amounts is ambiguous: no repair.
        let two = "10/13/2026  85025  CBC  1  $48.00  $20.00";
        let mut case = Case {
            documents: vec![Document {
                pages: vec![Page {
                    number: 1,
                    text: two.into(),
                }],
                ..doc()
            }],
            records: vec![line(two, cbc("$240.00"))],
            findings: vec![],
        };
        verify_case(&mut case);
        assert!(matches!(
            case.records[0].verification,
            Verification::Unverified(_)
        ));
        // The code must still be right: a wrong code is not repaired.
        let mut wrong_code = cbc("$240.00");
        wrong_code.code = Some("99213".into());
        let mut case = Case {
            documents: vec![doc()],
            records: vec![line(CBC_ROW, wrong_code)],
            findings: vec![],
        };
        verify_case(&mut case);
        assert!(matches!(
            case.records[0].verification,
            Verification::Unverified(_)
        ));
    }

    #[test]
    fn empty_totals_fields_are_read_from_their_labels() {
        let block =
            "Total charges: 430.00   Adjustments: -0.00   Payments: -0.00   Amount due: 430.00";
        let d = Document {
            pages: vec![Page {
                number: 1,
                text: block.into(),
            }],
            ..doc()
        };
        let header = Record::new(
            RecordKind::BillHeader,
            0,
            SourceRef {
                doc_id: "bill".into(),
                page: 1,
                source_text: block.into(),
            },
            RecordData::Header(HeaderData {
                total_charges: Some("$430.00".into()),
                ..Default::default()
            }),
        );
        let mut case = Case {
            documents: vec![d],
            records: vec![header],
            findings: vec![],
        };
        verify_case(&mut case);
        let h = case.records[0].header().unwrap();
        assert_eq!(
            h.total_charges.as_deref(),
            Some("$430.00"),
            "filled fields are kept"
        );
        assert_eq!(h.adjustments.as_deref(), Some("-0.00"));
        assert_eq!(h.balance_due.as_deref(), Some("430.00"));
        assert_eq!(h.plan_paid, None, "EOB fields stay empty on a bill");
        assert_eq!(
            labelled_amount("Claim total billed 78.00   Plan paid 37.44", "plan paid"),
            Some("37.44")
        );
        assert_eq!(
            labelled_amount("Payments received (see below)  Total 5.00", "payments"),
            None,
            "not straight after"
        );
    }

    #[test]
    fn verify_case_marks_every_record() {
        let mut case = Case {
            documents: vec![doc()],
            records: vec![line(CBC_ROW, cbc("$48.00")), {
                let mut r = line(CBC_ROW, cbc("$48.00"));
                r.source.doc_id = "missing".into();
                r
            }],
            findings: vec![],
        };
        verify_case(&mut case);
        assert!(case.records[0].is_verified());
        assert!(matches!(
            case.records[1].verification,
            Verification::Unverified(_)
        ));
    }
}

#[cfg(test)]
mod robustness {
    use super::*;
    use crate::model::{DocKind, LineData, Page, RecordKind, SourceRef};

    /// Small deterministic PRNG so the test needs no extra crates.
    struct Rng(u64);
    impl Rng {
        fn next(&mut self) -> u64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            self.0
        }
        fn text(&mut self, len: usize) -> String {
            const PIECES: &[&str] = &[
                "$",
                "48.00",
                " ",
                "  ",
                "\n",
                "85025",
                "10/13/2026",
                "é",
                "€",
                "日本",
                "🙂",
                "(",
                ")",
                "-RT",
                "1",
                ",",
                ".",
                "Total",
                "\t",
                "ß",
                "İ",
            ];
            (0..len)
                .map(|_| PIECES[(self.next() % PIECES.len() as u64) as usize])
                .collect()
        }
    }

    #[test]
    fn arbitrary_unicode_never_panics() {
        let mut rng = Rng(0x9E37_79B9_7F4A_7C15);
        for _ in 0..2000 {
            let page = rng.text(60);
            let start = (rng.next() % 40) as usize;
            let snippet: String =
                page.chars().skip(start).take(12).collect::<String>() + &rng.text(2);
            let doc = Document {
                id: "d".into(),
                name: "d".into(),
                kind: DocKind::Bill,
                pages: vec![Page {
                    number: 1,
                    text: page,
                }],
                unread_pages: vec![],
            };
            let rec = Record::new(
                RecordKind::BillLine,
                0,
                SourceRef {
                    doc_id: "d".into(),
                    page: 1,
                    source_text: snippet,
                },
                RecordData::Line(LineData {
                    date: Some(rng.text(2)),
                    code: Some(rng.text(1)),
                    units: Some(1),
                    charge: Some(rng.text(2)),
                    ..Default::default()
                }),
            );
            let _ = verify_record(&rec, &doc);
        }
    }

    #[test]
    fn fuzzy_search_on_a_long_page_is_fast_enough() {
        let row = |i: usize| {
            format!(
                "10/{:02}/2026  8{i:04}  Some service description here  1  ${i}.00\n",
                i % 28 + 1
            )
        };
        let page: String = (0..120).map(row).collect();
        assert!(page.len() > 7000);
        let doc = Document {
            id: "d".into(),
            name: "d".into(),
            kind: DocKind::Bill,
            pages: vec![Page {
                number: 1,
                text: page,
            }],
            unread_pages: vec![],
        };
        // Absent from the page: forces the full fuzzy scan.
        let rec = Record::new(
            RecordKind::BillLine,
            0,
            SourceRef {
                doc_id: "d".into(),
                page: 1,
                source_text: "11/30/2026  99999  Nothing like this at all  9  $999.99".into(),
            },
            RecordData::Line(LineData {
                code: Some("99999".into()),
                ..Default::default()
            }),
        );
        let start = std::time::Instant::now();
        for _ in 0..5 {
            assert!(matches!(
                verify_record(&rec, &doc),
                Verification::Unverified(_)
            ));
        }
        let per = start.elapsed() / 5;
        // Generous bound for unoptimized test builds on slow CI machines.
        assert!(
            per < std::time::Duration::from_secs(2),
            "fuzzy scan took {per:?}"
        );
        eprintln!("fuzzy scan of {} chars: {per:?}", doc.pages[0].text.len());
    }
}
