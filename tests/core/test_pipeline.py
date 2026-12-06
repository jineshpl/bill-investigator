from decimal import Decimal

import pytest

import investigator.modules  # noqa: F401  (registers the module)
from investigator.core.backend import ModelResult
from investigator.core.classify import Classification
from investigator.core.ingest import IngestError
from investigator.core.models import Usage
from investigator.core.pipeline import run_case
from investigator.core.registry import register
from investigator.modules.medical_bill.module import medical_bill
from investigator.modules.medical_bill.schemas import (
    BillExtraction,
    BillHeader,
    BillLineItem,
    EobExtraction,
    EobHeader,
    EobLineItem,
    UpcodingJudgement,
)
from tests.fixtures.make_fixtures import make_lines_pdf

USAGE = Usage(input_tokens=10, output_tokens=2, cost_usd=Decimal("0.5"))
LINE = "12/05/2026 36415 Blood draw 1 $10.00"
PHANTOM = "12/05/2026 99999 Phantom service 1 $5.00"


@pytest.fixture(autouse=True)
def _registered():
    register(medical_bill)  # idempotent; survives registry-clearing tests


def bill_line(text, code="36415", desc="Blood draw", charge="$10.00"):
    return BillLineItem(
        page=1, source_text=text, date_of_service="12/05/2026", code=code, modifiers=[],
        code_type="CPT", description=desc, units=1, charge=charge,
        adjustment=None, payment=None, line_balance=None,
    )


def bill_extraction(*lines):
    header = BillHeader(
        page=1, source_text="Acme Clinic Statement", provider="Acme Clinic", account_number=None,
        statement_date=None, total_charges=None, adjustments=None, payments=None, balance_due=None,
    )
    return BillExtraction(header=header, is_itemized=True, line_items=list(lines))


def eob_extraction():
    header = EobHeader(
        page=1, source_text="Plan Explanation of Benefits", payer="Plan", claim_number=None,
        processed_date=None, total_billed=None, total_plan_paid=None, total_patient_responsibility=None,
    )
    line = EobLineItem(
        page=1, source_text=LINE, date_of_service="12/05/2026", code="36415", modifiers=[],
        billed="$10.00", allowed=None, plan_paid=None, deductible=None, copay=None,
        coinsurance=None, not_covered=None, patient_responsibility=None, remark_codes=[],
    )
    return EobExtraction(header=header, line_items=[line])


class FakeBackend:
    name = "fake"

    def __init__(self, bill):
        self.bill = bill
        self.calls = 0

    def extract(self, doc, schema, instructions, effort):
        self.calls += 1
        text = doc.pages[0].text
        if schema is Classification:
            kind = (
                "itemized_bill" if "Acme Clinic" in text
                else "eob" if "Explanation of Benefits" in text
                else "unrecognized"
            )
            return ModelResult(Classification(kind=kind, reason="fake"), USAGE)
        if schema is BillExtraction:
            return ModelResult(self.bill, USAGE)
        if schema is EobExtraction:
            return ModelResult(eob_extraction(), USAGE)
        if schema is UpcodingJudgement:
            return ModelResult(UpcodingJudgement(concern=False, reason="n/a"), USAGE)
        raise AssertionError(schema)

    def generate(self, instructions, inputs, effort):
        raise NotImplementedError


def make_pair(tmp_path):
    bill = make_lines_pdf(tmp_path / "bill.pdf", [["Acme Clinic Statement", LINE, LINE]])
    eob = make_lines_pdf(tmp_path / "eob.pdf", [["Plan Explanation of Benefits", LINE]])
    return bill, eob


def test_pipeline_end_to_end_fake(tmp_path):
    bill, eob = make_pair(tmp_path)
    backend = FakeBackend(bill_extraction(bill_line(LINE), bill_line(LINE)))
    case = run_case([bill, eob], backend, tmp_path / "work", case_id="t1")
    assert case.id == "t1" and case.module_id == "medical_bill"
    assert [d.id for d in case.documents] == ["d1", "d2"]
    assert [d.kind for d in case.documents] == ["itemized_bill", "eob"]
    dups = [f for f in case.findings if f.rule_id == "duplicate_charge"]
    assert len(dups) == 1
    for f in case.findings:
        assert all(case.record(e).verified for e in f.evidence)
    assert all(r.verified for r in case.records)
    # 2 classifications + 2 extractions (36415 is not an E/M code: no judgement call)
    assert backend.calls == 4
    assert case.usage.input_tokens == 40 and case.usage.cost_usd == Decimal("2.0")


def test_pipeline_unrecognized_doc(tmp_path):
    bill, _ = make_pair(tmp_path)
    menu = make_lines_pdf(tmp_path / "menu.pdf", [["Joe's restaurant menu", "Soup $5.00"]])
    case = run_case([menu, bill], FakeBackend(bill_extraction(bill_line(LINE))), tmp_path / "w")
    kinds = {d.id: d.kind for d in case.documents}
    assert kinds == {"d1": "unrecognized", "d2": "itemized_bill"}
    assert case.module_id == "medical_bill"
    assert not [r for r in case.records if r.doc_id == "d1"]


def test_pipeline_only_unrecognized_gives_no_module(tmp_path):
    menu = make_lines_pdf(tmp_path / "menu.pdf", [["Joe's restaurant menu"]])
    case = run_case([menu], FakeBackend(None), tmp_path / "w")
    assert case.module_id is None and case.findings == [] and case.records == []
    assert case.documents[0].kind == "unrecognized"
    assert case.usage.input_tokens == 10


def test_pipeline_invented_snippet_dropped(tmp_path):
    bill, _ = make_pair(tmp_path)
    ghost = bill_line(PHANTOM, code="99999", desc="Phantom service", charge="$5.00")
    backend = FakeBackend(bill_extraction(bill_line(LINE), bill_line(LINE), ghost))
    case = run_case([bill], backend, tmp_path / "w")
    phantom = [r for r in case.records if r.source.source_text == PHANTOM]
    assert len(phantom) == 1 and phantom[0].verified is False
    for f in case.findings:
        assert phantom[0].id not in f.evidence
        assert all(case.record(e).verified for e in f.evidence)


def test_pipeline_ingest_error_propagates(tmp_path):
    with pytest.raises(IngestError):
        run_case([tmp_path / "missing.pdf"], FakeBackend(None), tmp_path / "w")
