"""Deterministic verifier: confirms cited snippets really appear on the named page."""
from __future__ import annotations

import re
from decimal import Decimal

from rapidfuzz import fuzz

from investigator.core.models import Document, Record
from investigator.core.money import parse_money

_DASHES = dict.fromkeys(map(ord, "‐‑‒–—―−"), "-")
_QUOTES = {
    **dict.fromkeys(map(ord, "‘’‚‛′"), "'"),
    **dict.fromkeys(map(ord, "“”„‟″"), '"'),
}
_MONEY_TOKEN = re.compile(r"\(?-?\$?\d[\d,]*\.?\d*\)?(\s?CR)?")


def normalize(s: str) -> str:
    """Lowercase, collapse whitespace, unify dashes and quotes."""
    s = s.translate(_DASHES).translate(_QUOTES).lower()
    return " ".join(s.split())


def _money_values(text: str) -> set[Decimal]:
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


def verify_record(
    record: Record, doc: Document, money_fields: list[str], threshold: int = 90
) -> Record:
    page = next((p for p in doc.pages if p.number == record.source.page), None)
    if page is None:
        return _with(record, False, f"page {record.source.page} not found")

    snippet, page_text = normalize(record.source.source_text), normalize(page.text)
    if not snippet:
        return _with(record, False, "empty source_text")
    # partial_ratio swaps its arguments when the snippet is longer, so guard explicitly.
    score = 0.0 if len(snippet) > len(page_text) else fuzz.partial_ratio(snippet, page_text)
    if score < threshold:
        return _with(
            record,
            False,
            f"source_text not found on page {page.number} (best score {round(score)})",
        )

    present = _money_values(record.source.source_text)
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
            return _with(record, False, f"{field} {raw} not in source_text")
    return _with(record, True, None)


def verify_all(
    records: list[Record],
    docs: dict[str, Document],
    money_fields_by_type: dict[str, list[str]],
) -> list[Record]:
    return [
        verify_record(r, docs[r.doc_id], money_fields_by_type.get(r.type, []))
        for r in records
    ]
