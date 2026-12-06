from __future__ import annotations

from decimal import Decimal

from investigator.core.backend import ModelBackend
from investigator.core.models import Case, Finding
from investigator.modules.medical_bill.checks._common import money, verified_records
from investigator.modules.medical_bill.matching import _code, match_lines, parse_date

_TOLERANCE = Decimal("0.01")
_CENT = Decimal("0.01")


def _fmt(d: Decimal) -> str:
    return f"${d:,.2f}"


def _all(case: Case, type_: str):
    return [r for r in case.records if r.type == type_]


def _key(r):
    """(date, normalized code) as matching sees them."""
    return parse_date(r.data.get("date_of_service")), _code(r)


def _single_headers(case: Case):
    """The one verified bill header and EOB header, or (None, None) when ambiguous."""
    if len(_all(case, "bill_header")) != 1 or len(_all(case, "eob_header")) != 1:
        return None, None
    bills = verified_records(case, "bill_header")
    eobs = verified_records(case, "eob_header")
    if not bills or not eobs:
        return None, None
    return bills[0], eobs[0]


class BillEobAmountMismatch:
    id = "bill_eob_amount_mismatch"
    kind = "deterministic"

    def run(self, case: Case, backend: ModelBackend | None) -> list[Finding]:
        findings = self._claim_level(case) + self._line_level(case)
        return findings

    def _claim_level(self, case: Case) -> list[Finding]:
        bill, eob = _single_headers(case)
        if bill is None:
            return []
        balance = money(bill.data.get("balance_due"))
        responsibility = money(eob.data.get("total_patient_responsibility"))
        if balance is None or responsibility is None:
            return []
        excess = balance - responsibility
        if excess <= _TOLERANCE:
            return []
        return [
            Finding(
                rule_id=self.id,
                severity="high",
                title="Balance due is higher than the EOB patient responsibility",
                explanation=(
                    f"The bill states a balance due of {_fmt(balance)}, while the EOB lists "
                    f"a total patient responsibility of {_fmt(responsibility)}. It may be "
                    "worth asking the provider to explain the difference."
                ),
                dollar_impact=excess.quantize(_CENT),
                evidence=[bill.id, eob.id],
                confidence="deterministic",
            )
        ]

    def _line_level(self, case: Case) -> list[Finding]:
        findings = []
        bill_lines, eob_lines = _all(case, "bill_line"), _all(case, "eob_line")
        for m in match_lines(bill_lines, eob_lines):
            if m.eob is None or not (m.bill.verified and m.eob.verified):
                continue
            # Split or aggregated services: one-to-one comparison is not meaningful.
            if (
                sum(_key(b) == _key(m.bill) for b in bill_lines) > 1
                or sum(_key(e) == _key(m.eob) for e in eob_lines) > 1
            ):
                continue
            balance = money(m.bill.data.get("line_balance"))
            responsibility = money(m.eob.data.get("patient_responsibility"))
            if balance is None or responsibility is None:
                continue
            excess = balance - responsibility
            if excess <= _TOLERANCE:
                continue
            code = m.bill.data.get("code") or "this service"
            findings.append(
                Finding(
                    rule_id=self.id,
                    severity="high",
                    title=f"Line balance for {code} differs from the EOB",
                    explanation=(
                        f"The bill shows a balance of {_fmt(balance)} for {code} on "
                        f"{m.bill.data.get('date_of_service')}, while the EOB lists a patient "
                        f"responsibility of {_fmt(responsibility)} for it. It may be worth "
                        "asking the provider to explain the difference."
                    ),
                    dollar_impact=excess.quantize(_CENT),
                    evidence=[m.bill.id, m.eob.id],
                    confidence="deterministic",
                )
            )
        return findings


class BilledNotOnEob:
    id = "billed_not_on_eob"
    kind = "deterministic"

    def run(self, case: Case, backend: ModelBackend | None) -> list[Finding]:
        if not _all(case, "eob_header"):
            return []
        eob_lines = _all(case, "eob_line")
        if not eob_lines:
            return []
        # An unreadable EOB line could be the missing match, so do not guess.
        if any(not r.verified for r in eob_lines):
            return []
        findings = []
        for m in match_lines(_all(case, "bill_line"), eob_lines):
            if m.method != "none" or not m.bill.verified:
                continue
            key = _key(m.bill)
            # No date to compare, or an EOB line already covers this date and code
            # (split or aggregated service): stay silent.
            if key[0] is None or any(_key(e) == key for e in eob_lines):
                continue
            code = m.bill.data.get("code") or "a service"
            charge = money(m.bill.data.get("charge"))
            amount = f" ({_fmt(charge)})" if charge is not None else ""
            findings.append(
                Finding(
                    rule_id=self.id,
                    severity="medium",
                    title=f"Billed line {code} not found on the EOB",
                    explanation=(
                        f"The bill lists a charge for {code}{amount} on "
                        f"{m.bill.data.get('date_of_service')} that we could not find on the "
                        "EOB. It may be worth asking the provider or the plan whether this "
                        "service was submitted for the claim."
                    ),
                    dollar_impact=charge,
                    evidence=[m.bill.id],
                    confidence="deterministic",
                )
            )
        return findings


class PaymentNotCredited:
    id = "payment_not_credited"
    kind = "deterministic"

    def run(self, case: Case, backend: ModelBackend | None) -> list[Finding]:
        bill, eob = _single_headers(case)
        if bill is None:
            return []
        if bill.data.get("payments") is None:
            return []
        plan_paid = money(eob.data.get("total_plan_paid"))
        payments = money(bill.data.get("payments"))
        if plan_paid is None or payments is None or plan_paid <= 0:
            return []
        adjustments = abs(money(bill.data.get("adjustments")) or Decimal(0))
        credited = abs(payments) + adjustments
        shortfall = plan_paid - credited
        if shortfall <= _TOLERANCE:
            return []
        return [
            Finding(
                rule_id=self.id,
                severity="high",
                title="Plan payment may not be reflected on the bill",
                explanation=(
                    f"The EOB shows the plan paid {_fmt(plan_paid)}, while the bill shows "
                    f"payments and adjustments totaling {_fmt(credited)}. It may be worth "
                    "asking the provider whether the plan's payment has been applied."
                ),
                dollar_impact=shortfall.quantize(_CENT),
                evidence=[bill.id, eob.id],
                confidence="deterministic",
            )
        ]
