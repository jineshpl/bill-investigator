"""Deterministic verifier: confirms cited records really appear on the named page.

The snippet (`source_text`) is only used to LOCATE the record on the page: it is
fuzzy-aligned to the page text, and every value the record claims is then checked
against the aligned page window, never against the snippet itself. A snippet the
model made up (or misread) can still score high on fuzzy similarity, but the
amounts, code, date and units it carries must actually be printed on the page.
"""
from __future__ import annotations

import re
from collections.abc import Collection, Iterable
from decimal import Decimal

from rapidfuzz import fuzz

from investigator.core.dates import parse_date
from investigator.core.models import Document, Record
from investigator.core.money import parse_money

_DASHES = dict.fromkeys(map(ord, "‐‑‒–—―−"), "-")
_QUOTES = {
    **dict.fromkeys(map(ord, "‘’‚‛′"), "'"),
    **dict.fromkeys(map(ord, "“”„‟″"), '"'),
}
_MONEY_TOKEN = re.compile(r"\(?-?\$?\d[\d,]*\.?\d*\)?(\s?CR)?", re.IGNORECASE)
_DATE_TOKEN = re.compile(r"\d{1,4}[/-]\d{1,2}[/-]\d{1,4}")
_WORD = re.compile(r"[0-9a-z]+")


def normalize(s: str) -> str:
    """Lowercase, collapse whitespace, unify dashes and quotes."""
    s = s.translate(_DASHES).translate(_QUOTES).lower()
    return " ".join(s.split())


def money_values(text: str) -> set[Decimal]:
    values: set[Decimal] = set()
    for m in _MONEY_TOKEN.finditer(text):
        try:
            v = parse_money(m.group(0))
        except ValueError:
            continue
        if v is not None:
            values.add(abs(v))
    return values


def _with(record: Record, verified: bool, note: str | None) -> Record:
    return record.model_copy(update={"verified": verified, "verify_note": note})


def words(text: str) -> set[str]:
    """Alphanumeric tokens of normalized text (so "73560-rt" gives "73560" and "rt")."""
    return set(_WORD.findall(text))


def _align(snippet: str, page_text: str) -> tuple[float, int, int]:
    """Best fuzzy score and the [start, end) span of page_text, widened to whole tokens."""
    # partial_ratio swaps its arguments when the snippet is longer, so guard explicitly.
    if len(snippet) > len(page_text):
        return 0.0, 0, 0
    al = fuzz.partial_ratio_alignment(snippet, page_text)
    start, end = al.dest_start, al.dest_end
    while start > 0 and not page_text[start - 1].isspace():
        start -= 1
    while end < len(page_text) and not page_text[end].isspace():
        end += 1
    return al.score, start, end


def aligned_windows(snippets: Iterable[str], page_text: str, threshold: int = 90) -> list[str]:
    """Every separate place on the page any of the snippets aligns to (normalized text).

    Each match is masked before the next search, so one printed row is counted once
    even when several snippets describe it.
    """
    text = normalize(page_text)
    found: list[str] = []
    for snippet in dict.fromkeys(normalize(s) for s in snippets):
        while snippet:
            score, start, end = _align(snippet, text)
            if score < threshold or end <= start:
                break
            found.append(text[start:end])
            text = text[:start] + "\0" * (end - start) + text[end:]
    return found


def line_problem(record: Record, window: str) -> str | None:
    """For a line record: its code, service date and units must be printed in the window."""
    tokens = words(window)
    code = record.data.get("code")
    if code is not None and str(code).strip():
        norm = normalize(str(code))
        if norm not in tokens:
            return f"code {code} not on the page at the cited row"
    raw_date = record.data.get("date_of_service")
    if raw_date is not None and str(raw_date).strip():
        day = parse_date(str(raw_date))
        if day is None:
            found = normalize(str(raw_date)) in window
        else:
            found = any(parse_date(t) == day for t in _DATE_TOKEN.findall(window))
        if not found:
            return f"date {raw_date} not on the page at the cited row"
    units = record.data.get("units")
    if isinstance(units, int) and not isinstance(units, bool):
        if str(units) not in window.split():
            return f"units {units} not on the page at the cited row"
    return None


def verify_record(
    record: Record,
    doc: Document,
    money_fields: list[str],
    threshold: int = 90,
    *,
    check_line_fields: bool = False,
) -> Record:
    """Verify one record against its cited page.

    Every money field must appear among the money tokens of the aligned page window.
    With check_line_fields, the record's `code`, `date_of_service` and `units` (when
    present) must also appear as tokens in that window.
    """
    page = next((p for p in doc.pages if p.number == record.source.page), None)
    if page is None:
        return _with(record, False, f"page {record.source.page} not found")

    snippet, page_text = normalize(record.source.source_text), normalize(page.text)
    if not snippet:
        return _with(record, False, "empty source_text")
    score, start, end = _align(snippet, page_text)
    window = page_text[start:end]
    if score < threshold:
        return _with(
            record,
            False,
            f"source_text not found on page {page.number} (best score {round(score)})",
        )

    present = money_values(window)
    for field in money_fields:
        raw = record.data.get(field)
        if raw is None:
            continue
        try:
            value = parse_money(str(raw))
        except ValueError:
            value = None
        if value is None:
            return _with(record, False, f"{field} {raw!r} is not a parseable amount")
        if abs(value) not in present:
            return _with(record, False, f"{field} {raw} not on the page at the cited row")
    if check_line_fields:
        problem = line_problem(record, window)
        if problem:
            return _with(record, False, problem)
    return _with(record, True, None)


def verify_all(
    records: list[Record],
    docs: dict[str, Document],
    money_fields_by_type: dict[str, list[str]],
    line_types: Collection[str] = (),
) -> list[Record]:
    return [
        verify_record(
            r,
            docs[r.doc_id],
            money_fields_by_type.get(r.type, []),
            check_line_fields=r.type in line_types,
        )
        for r in records
    ]
