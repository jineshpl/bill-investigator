from __future__ import annotations

import csv
from collections import defaultdict
from decimal import Decimal
from functools import cache
from pathlib import Path

from investigator.core.backend import ModelBackend
from investigator.core.models import Case, Finding, Record
from investigator.core.verify import aligned_windows, line_problem, money_values
from investigator.modules.medical_bill.checks._common import money, verified_records
from investigator.modules.medical_bill.matching import parse_date

_TOLERANCE = Decimal("0.01")
_CENT = Decimal("0.01")
_CODES_CSV = Path(__file__).resolve().parent.parent / "reference" / "codes.csv"


def _fmt(d: Decimal) -> str:
    return f"${d:,.2f}"


@cache
def _reference() -> dict[str, int]:
    """Max units per day by code, for codes that have one."""
    out: dict[str, int] = {}
    with _CODES_CSV.open(newline="", encoding="utf-8") as f:
        for row in csv.DictReader(f):
            m = (row.get("max_units_per_day") or "").strip()
            if m:
                out[row["code"].strip().upper()] = int(m)
    return out


def _code(r) -> str | None:
    c = r.data.get("code")
    return str(c).strip().upper() if c is not None and str(c).strip() else None


def _printed_times(case: Case, lines: list[Record], charge: Decimal) -> int:
    """How many separate printed rows on the cited pages carry this line.

    A row counts when one of the records' snippets aligns to it and the row prints
    the charge and a record's code, service date and units.
    """
    doc = next((d for d in case.documents if d.id == lines[0].doc_id), None)
    if doc is None:
        return 0
    pages = [p for p in doc.pages if p.number in {r.source.page for r in lines}]
    amount = abs(charge)
    snippets = [r.source.source_text for r in lines]
    return sum(
        1
        for p in pages
        for w in aligned_windows(snippets, p.text)
        if amount in money_values(w) and any(line_problem(r, w) is None for r in lines)
    )


class DuplicateCharge:
    """Same code, date, modifiers and charge on two or more rows of one bill.

    A group of n records flags only if the row is printed at least n times on the
    cited pages, so one printed row extracted twice is not a duplicate.
    """

    id = "duplicate_charge"
    kind = "deterministic"

    def run(self, case: Case, backend: ModelBackend | None) -> list[Finding]:
        groups = defaultdict(list)
        for r in verified_records(case, "bill_line"):
            code = _code(r)
            day = parse_date(r.data.get("date_of_service"))
            charge = money(r.data.get("charge"))
            if code is None or day is None or charge is None:
                continue
            mods = frozenset(
                str(m).strip().upper() for m in (r.data.get("modifiers") or []) if str(m).strip()
            )
            groups[(r.doc_id, day, code, mods, charge)].append(r)
        findings = []
        for (_doc, day, code, _mods, charge), lines in groups.items():
            n = len(lines)
            if n < 2 or _printed_times(case, lines, charge) < n:
                continue
            printed = lines[0].data.get("date_of_service")
            findings.append(
                Finding(
                    rule_id=self.id,
                    severity="high",
                    title=f"Charge for {code} appears {n} times",
                    explanation=(
                        f"This charge appears {n} times for the same service on {printed}: "
                        f"code {code}, {_fmt(charge)} each. It may be worth asking the "
                        "provider whether the service was performed more than once."
                    ),
                    dollar_impact=charge * (n - 1),
                    evidence=[r.id for r in lines],
                    confidence="deterministic",
                )
            )
        return findings


class TotalsDontAddUp:
    id = "totals_dont_add_up"
    kind = "deterministic"

    def run(self, case: Case, backend: ModelBackend | None) -> list[Finding]:
        headers = verified_records(case, "bill_header")
        if not headers:
            return []
        header = headers[0]
        lines = [r for r in verified_records(case, "bill_line") if r.doc_id == header.doc_id]
        all_verified = all(
            r.verified for r in case.records if r.type == "bill_line" and r.doc_id == header.doc_id
        )
        total = money(header.data.get("total_charges"))
        if total is None:
            return []
        problems: list[str] = []
        diffs: list[Decimal] = []

        if header.data.get("is_itemized") is True and lines and all_verified:
            charges = [money(r.data.get("charge")) for r in lines]
            if all(c is not None for c in charges):
                line_sum = sum(charges, Decimal(0))
                diff = abs(line_sum - total)
                if diff > _TOLERANCE:
                    diffs.append(diff)
                    problems.append(
                        f"the line charges add up to {_fmt(line_sum)}, but the stated total "
                        f"charges are {_fmt(total)}"
                    )

        balance = money(header.data.get("balance_due"))
        if balance is not None:
            adj = abs(money(header.data.get("adjustments")) or Decimal(0))
            pay = abs(money(header.data.get("payments")) or Decimal(0))
            expected = total - adj - pay
            diff = abs(expected - balance)
            if diff > _TOLERANCE:
                diffs.append(diff)
                problems.append(
                    f"total charges less adjustments and payments come to {_fmt(expected)}, "
                    f"but the stated balance due is {_fmt(balance)}"
                )

        if not problems:
            return []
        return [
            Finding(
                rule_id=self.id,
                severity="medium",
                title="Bill totals do not match",
                explanation="On this bill, " + "; and ".join(problems) + ".",
                dollar_impact=max(diffs).quantize(_CENT),
                evidence=[header.id] + [r.id for r in lines],
                confidence="deterministic",
            )
        ]


class UnitsOutlier:
    id = "units_outlier"
    kind = "deterministic"

    def run(self, case: Case, backend: ModelBackend | None) -> list[Finding]:
        ref = _reference()
        findings = []
        for r in verified_records(case, "bill_line"):
            code = _code(r)
            units = r.data.get("units")
            if code is None or code not in ref or not isinstance(units, int):
                continue
            limit = ref[code]
            if units <= limit:
                continue
            charge = money(r.data.get("charge"))
            impact = (
                (charge * (units - limit) / units).quantize(_CENT) if charge is not None else None
            )
            findings.append(
                Finding(
                    rule_id=self.id,
                    severity="medium",
                    title=f"{units} units billed for {code}",
                    explanation=(
                        f"Code {code} is billed with {units} units on "
                        f"{r.data.get('date_of_service')}. The usual maximum in our reference "
                        f"list is {limit} per day. It may be worth asking the provider to "
                        "confirm the number of units."
                    ),
                    dollar_impact=impact,
                    evidence=[r.id],
                    confidence="deterministic",
                )
            )
        return findings


class SummaryBillOnly:
    id = "summary_bill_only"
    kind = "deterministic"

    def run(self, case: Case, backend: ModelBackend | None) -> list[Finding]:
        return [
            Finding(
                rule_id=self.id,
                severity="low",
                title="Bill is a summary without itemized charges",
                explanation=(
                    "This bill does not list individual services, so the charges cannot be "
                    "checked line by line. An itemized bill can be requested from the provider."
                ),
                dollar_impact=None,
                evidence=[h.id],
                confidence="deterministic",
            )
            for h in verified_records(case, "bill_header")
            if h.data.get("is_itemized") is False
        ]
