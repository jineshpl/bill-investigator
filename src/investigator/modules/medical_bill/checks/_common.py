from __future__ import annotations

from investigator.core.models import Case, Record
from investigator.core.money import parse_money


def verified_records(case: Case, type: str) -> list[Record]:
    """Records of one type that passed verification. Checks may cite nothing else."""
    return [r for r in case.records if r.type == type and r.verified]


def money(s: str | None):
    """Parse a printed amount; None when absent or unparseable."""
    try:
        return parse_money(s)
    except ValueError:
        return None
