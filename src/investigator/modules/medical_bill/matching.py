from __future__ import annotations

import logging
from dataclasses import dataclass
from datetime import date, datetime
from typing import Literal

from investigator.core.models import Record
from investigator.core.money import parse_money

log = logging.getLogger(__name__)

_DATE_FORMATS = ("%m/%d/%Y", "%m/%d/%y", "%Y-%m-%d")


@dataclass
class Match:
    bill: Record
    eob: Record | None
    method: Literal["date_code", "date_amount", "none"]


def parse_date(s: str | None) -> date | None:
    if not s:
        return None
    for fmt in _DATE_FORMATS:
        try:
            return datetime.strptime(s.strip(), fmt).date()
        except ValueError:
            continue
    return None


def _code(r: Record) -> str | None:
    c = r.data.get("code")
    if c is None or not str(c).strip():
        return None
    return str(c).strip().upper()


def _mods(r: Record) -> frozenset[str]:
    return frozenset(str(m).strip().upper() for m in (r.data.get("modifiers") or []) if str(m).strip())


def _money(s: str | None):
    try:
        return parse_money(s)
    except ValueError:
        return None


def _same_date(bill: Record, eob: Record) -> bool:
    b = parse_date(bill.data.get("date_of_service"))
    return b is not None and b == parse_date(eob.data.get("date_of_service"))


def _date_code(bill: Record, eob: Record) -> bool:
    code = _code(bill)
    return (
        code is not None
        and code == _code(eob)
        and _mods(bill) == _mods(eob)
        and _same_date(bill, eob)
    )


def _date_amount(bill: Record, eob: Record) -> bool:
    if _code(bill) is not None and _code(eob) is not None:
        return False  # both coded: a conflict in code or modifiers never falls back
    charge = _money(bill.data.get("charge"))
    return charge is not None and charge == _money(eob.data.get("billed")) and _same_date(bill, eob)


def match_lines(bill_lines: list[Record], eob_lines: list[Record]) -> list[Match]:
    """One Match per bill line, one-to-one. Pass 1 date+code+modifiers, pass 2 date+amount."""
    used: set[str] = set()
    results: list[Match | None] = [None] * len(bill_lines)
    passes = (("date_code", _date_code), ("date_amount", _date_amount))
    for method, pred in passes:
        for i, bill in enumerate(bill_lines):
            if results[i] is not None:
                continue
            for eob in eob_lines:
                if eob.id not in used and pred(bill, eob):
                    used.add(eob.id)
                    results[i] = Match(bill, eob, method)  # type: ignore[arg-type]
                    if method == "date_amount":
                        log.warning(
                            "matched bill line %s to EOB line %s by date and amount only",
                            bill.id, eob.id,
                        )
                    break
    return [r or Match(b, None, "none") for r, b in zip(results, bill_lines)]
