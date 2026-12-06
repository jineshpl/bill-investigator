from __future__ import annotations

from pathlib import Path

import pytest

from investigator.core.extract import extract_document
from investigator.core.models import Document, Usage
from investigator.core.registry import get_module
from investigator.modules.medical_bill import prompts
from investigator.modules.medical_bill.module import medical_bill
from investigator.modules.medical_bill.schemas import (
    BillExtraction,
    BillHeader,
    BillLineItem,
    EobExtraction,
    EobHeader,
    EobLineItem,
)
from tests.fakes import CannedExtractBackend


def _doc(kind: str | None = "itemized_bill") -> Document:
    return Document(id="d1", path=Path("x.pdf"), media_type="application/pdf", pages=[], kind=kind)


def _line(page: int, code: str) -> BillLineItem:
    return BillLineItem(
        date_of_service="01/02/2025",
        code=code,
        modifiers=["59"],
        code_type="CPT",
        description="Visit",
        units=1,
        charge="$100.00",
        adjustment=None,
        payment=None,
        line_balance="$100.00",
        page=page,
        source_text=f"01/02/2025 {code} Visit $100.00",
    )


def test_records_from_extraction():
    ext = BillExtraction(
        header=BillHeader(
            provider="Acme Clinic", account_number=None, statement_date=None, total_charges=None,
            adjustments=None, payments=None, balance_due=None, page=1, source_text="Acme Clinic",
        ),
        is_itemized=True,
        line_items=[_line(1, "99213"), _line(2, "85025")],
    )
    recs = medical_bill.records_from_extraction(_doc(), ext)
    assert [r.id for r in recs] == ["d1:bill_header:0", "d1:bill_line:0", "d1:bill_line:1"]
    assert [r.type for r in recs] == ["bill_header", "bill_line", "bill_line"]
    assert [r.source.page for r in recs] == [1, 1, 2]
    assert recs[2].source.source_text == "01/02/2025 85025 Visit $100.00"
    assert "page" not in recs[2].data and "source_text" not in recs[2].data
    assert recs[2].data["charge"] == "$100.00"
    assert all(r.doc_id == "d1" and not r.verified for r in recs)
    assert recs[0].data["is_itemized"] is True
    assert "is_itemized" not in recs[1].data


def test_extract_document_with_fake_backend():
    ext = EobExtraction(
        header=EobHeader(
            payer="Plan", claim_number=None, processed_date=None, total_billed=None,
            total_plan_paid=None, total_patient_responsibility=None, page=1, source_text="Plan EOB",
        ),
        line_items=[
            EobLineItem(
                date_of_service="01/02/2025",
                code="99213",
                modifiers=[],
                billed="$100.00",
                allowed=None,
                plan_paid="$0.00",
                deductible=None,
                copay=None,
                coinsurance=None,
                not_covered="$100.00",
                patient_responsibility="$100.00",
                remark_codes=["N130"],
                page=1,
                source_text="01/02/2025 99213 $100.00",
            )
        ],
    )
    usage = Usage(input_tokens=11, output_tokens=5)
    backend = CannedExtractBackend(ext, usage)
    recs, got = extract_document(_doc("eob"), medical_bill, backend)
    assert [r.type for r in recs] == ["eob_header", "eob_line"]
    assert got == usage
    schema, instructions, effort = backend.calls[0]
    assert schema is EobExtraction and instructions == prompts.EOB and effort == "medium"


def test_extract_document_rejects_bad_kind():
    backend = CannedExtractBackend(None)
    for kind in (None, "unrecognized"):
        with pytest.raises(ValueError):
            extract_document(_doc(kind), medical_bill, backend)
    assert backend.calls == []


def test_prompt_mentions_every_page():
    for p in (prompts.BILL, prompts.EOB):
        assert "every page" in p
        assert "verbatim" in p
    for p in (prompts.BILL, prompts.EOB):
        assert "Extract only per-service rows" in p
        assert "subtotal, page-total, carried-forward" in p
        assert "not per-service belong in the header" in p
        assert "totals block" in p and "must be null" in p
        assert "A printed $0.00 (or 0.00) is a value: copy it" in p
        assert "Use null only when the field is not printed at all" in p
    assert "1-based" in prompts.BILL and "is_itemized" in prompts.BILL


def test_module_wiring_and_registration():
    import investigator.modules  # noqa: F401

    assert get_module("medical_bill") is medical_bill
    schemas = medical_bill.extraction_schemas()
    assert schemas["itemized_bill"] is schemas["summary_bill"] is BillExtraction
    assert schemas["eob"] is EobExtraction
    assert set(medical_bill.document_kinds) == set(schemas)
    assert medical_bill.money_fields()["bill_line"] == [
        "charge", "adjustment", "payment", "line_balance",
    ]
    assert medical_bill.money_fields()["eob_line"] == [
        "billed", "plan_paid", "patient_responsibility",
    ]
    assert [c.id for c in medical_bill.checks()] == [
        "duplicate_charge", "totals_dont_add_up", "units_outlier", "summary_bill_only",
        "bill_eob_amount_mismatch", "billed_not_on_eob", "payment_not_credited", "possible_upcoding",
    ]
    assert medical_bill.eval_cases_dir().parts[-2:] == ("eval_cases", "medical_bill")


def test_core_does_not_import_modules():
    core = Path(__file__).resolve().parents[3] / "src" / "investigator" / "core"
    for f in core.glob("*.py"):
        assert "investigator.modules" not in f.read_text(), f.name
