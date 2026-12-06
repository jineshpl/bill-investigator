"""Case specification models and YAML loading.

The spec content itself encodes planted errors; the renderers print it
faithfully. The only tamper knobs are the explicit CaseSpec overrides below.
"""
from __future__ import annotations

from datetime import date
from decimal import Decimal
from pathlib import Path
from typing import Any, Literal

import yaml
from pydantic import BaseModel, ConfigDict, field_validator, model_validator

ZERO = Decimal(0)


def _dec(v: Any) -> Any:
    # YAML floats become Decimal via their shortest repr, never binary noise.
    return Decimal(str(v)) if isinstance(v, float) else v


class _Base(BaseModel):
    model_config = ConfigDict(extra="forbid")


class ProviderSpec(_Base):
    name: str
    address: str = ""
    account_number: str
    statement_date: date


class EobSpec(_Base):
    payer: str
    claim_number: str
    processed_date: date


class ExpectedFinding(_Base):
    rule_id: str
    codes: list[str] = []


class LineSpec(_Base):
    date: date
    code: str
    modifiers: list[str] = []
    description: str
    units: int = 1
    charge: Decimal
    # Optional EOB values; see the resolved_* helpers for defaults.
    allowed: Decimal | None = None
    plan_paid: Decimal | None = None
    patient_responsibility: Decimal | None = None
    not_covered: Decimal | None = None
    deductible: Decimal | None = None
    copay: Decimal | None = None
    coinsurance: Decimal | None = None
    remark_codes: list[str] = []
    omit_from_eob: bool = False
    allow_inconsistent: bool = False

    _coerce = field_validator(
        "charge", "allowed", "plan_paid", "patient_responsibility",
        "not_covered", "deductible", "copay", "coinsurance", mode="before",
    )(lambda cls, v: _dec(v))

    @property
    def code_with_modifiers(self) -> str:
        return "-".join([self.code, *self.modifiers])

    @property
    def eob_allowed(self) -> Decimal:
        return self.charge if self.allowed is None else self.allowed

    @property
    def eob_patient_responsibility(self) -> Decimal:
        return ZERO if self.patient_responsibility is None else self.patient_responsibility

    @property
    def eob_plan_paid(self) -> Decimal:
        if self.plan_paid is not None:
            return self.plan_paid
        return self.eob_allowed - self.eob_patient_responsibility


class CaseSpec(_Base):
    id: str
    variant: Literal["clean_pdf", "photo"] = "clean_pdf"
    bill_style: Literal["itemized", "itemized_with_line_balances", "summary"] = "itemized"
    provider: ProviderSpec
    payer: str
    lines: list[LineSpec]
    eob: EobSpec | None = None
    planted: list[str] = []
    expected_findings: list[ExpectedFinding] = []
    # Tamper knobs. totals_offset changes only the printed total_charges, NOT
    # the inputs of the balance math (balance = true charges - adj - pay).
    totals_offset: Decimal = ZERO
    bill_adjustments: Decimal | None = None
    bill_payments: Decimal | None = None
    balance_due: Decimal | None = None

    _coerce = field_validator(
        "totals_offset", "bill_adjustments", "bill_payments", "balance_due", mode="before"
    )(lambda cls, v: _dec(v))

    @model_validator(mode="after")
    def _check_eob_lines(self) -> "CaseSpec":
        if self.eob is None:
            return self
        for ln in self.eob_lines:
            if ln.allow_inconsistent:
                continue
            if ln.eob_allowed != ln.eob_plan_paid + ln.eob_patient_responsibility:
                raise ValueError(
                    f"line {ln.code_with_modifiers} on {ln.date}: allowed "
                    f"{ln.eob_allowed} != plan_paid {ln.eob_plan_paid} + "
                    f"patient_responsibility {ln.eob_patient_responsibility} "
                    "(set allow_inconsistent to plant this)"
                )
        return self

    @property
    def eob_lines(self) -> list[LineSpec]:
        return [ln for ln in self.lines if not ln.omit_from_eob]

    # Bill header values, derived from the EOB so a clean case is consistent.
    @property
    def true_total_charges(self) -> Decimal:
        return sum((ln.charge for ln in self.lines), ZERO)

    @property
    def printed_total_charges(self) -> Decimal:
        return self.true_total_charges + self.totals_offset

    @property
    def printed_adjustments(self) -> Decimal:
        if self.bill_adjustments is not None:
            return self.bill_adjustments
        if self.eob is None:
            return ZERO
        return sum((ln.charge - ln.eob_allowed for ln in self.eob_lines), ZERO)

    @property
    def printed_payments(self) -> Decimal:
        if self.bill_payments is not None:
            return self.bill_payments
        if self.eob is None:
            return ZERO
        return sum((ln.eob_plan_paid for ln in self.eob_lines), ZERO)

    @property
    def printed_balance_due(self) -> Decimal:
        if self.balance_due is not None:
            return self.balance_due
        return self.true_total_charges - self.printed_adjustments - self.printed_payments


def load_case(path: Path) -> CaseSpec:
    data = yaml.safe_load(Path(path).read_text())
    return CaseSpec.model_validate(data)
