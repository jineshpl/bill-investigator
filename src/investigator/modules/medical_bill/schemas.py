from __future__ import annotations

from typing import Literal

from pydantic import BaseModel


class Sourced(BaseModel):
    page: int  # 1-based page where the row appears
    source_text: str  # verbatim printed row


class BillLineItem(Sourced):
    date_of_service: str
    code: str | None
    modifiers: list[str]
    code_type: Literal["CPT", "HCPCS", "REV", "OTHER"] | None
    description: str
    units: int | None
    charge: str
    adjustment: str | None
    payment: str | None
    line_balance: str | None


class BillHeader(Sourced):
    provider: str
    account_number: str | None
    statement_date: str | None
    total_charges: str | None
    adjustments: str | None
    payments: str | None
    balance_due: str | None


class BillExtraction(BaseModel):
    header: BillHeader
    is_itemized: bool
    line_items: list[BillLineItem]


class EobLineItem(Sourced):
    date_of_service: str
    code: str | None
    modifiers: list[str]
    billed: str
    allowed: str | None
    plan_paid: str | None
    deductible: str | None
    copay: str | None
    coinsurance: str | None
    not_covered: str | None
    patient_responsibility: str | None
    remark_codes: list[str]


class EobHeader(Sourced):
    payer: str
    claim_number: str | None
    processed_date: str | None
    total_billed: str | None
    total_plan_paid: str | None
    total_patient_responsibility: str | None


class EobExtraction(BaseModel):
    header: EobHeader
    line_items: list[EobLineItem]


class UpcodingJudgement(BaseModel):
    concern: bool
    reason: str
