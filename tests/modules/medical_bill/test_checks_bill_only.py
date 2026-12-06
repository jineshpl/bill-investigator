from __future__ import annotations

from decimal import Decimal

from investigator.modules.medical_bill.checks import (
    DuplicateCharge,
    SummaryBillOnly,
    TotalsDontAddUp,
    UnitsOutlier,
)
from investigator.modules.medical_bill.checks._common import verified_records
from investigator.modules.medical_bill.module import medical_bill


def _run(check, case):
    return check.run(case, None)


def test_check_metadata():
    for cls, rid in [
        (DuplicateCharge, "duplicate_charge"),
        (TotalsDontAddUp, "totals_dont_add_up"),
        (UnitsOutlier, "units_outlier"),
        (SummaryBillOnly, "summary_bill_only"),
    ]:
        assert cls.id == rid and cls.kind == "deterministic"
    assert [type(c) for c in medical_bill.checks()][:4] == [
        DuplicateCharge, TotalsDontAddUp, UnitsOutlier, SummaryBillOnly,
    ]


# duplicate_charge

def test_duplicate_positive(make_case):
    case = make_case(bill_lines=[{}, {}, {"code": "85025", "charge": "$20.00"}])
    (f,) = _run(DuplicateCharge(), case)
    assert f.rule_id == "duplicate_charge" and f.severity == "high"
    assert f.confidence == "deterministic"
    assert f.dollar_impact == Decimal("100.00")
    assert f.evidence == ["bill:bill_line:0", "bill:bill_line:1"]
    assert "2 times" in f.explanation and "12/05/2026" in f.explanation


def test_duplicate_three_times_impact(make_case):
    case = make_case(bill_lines=[{}, {}, {}])
    (f,) = _run(DuplicateCharge(), case)
    assert f.dollar_impact == Decimal("200.00") and len(f.evidence) == 3


def test_duplicate_negative(make_case):
    case = make_case(bill_lines=[{}, {"date_of_service": "12/06/2026"}, {"charge": "$101.00"}])
    assert _run(DuplicateCharge(), case) == []


def test_duplicate_ignores_modifiers_and_units(make_case):
    case = make_case(bill_lines=[
        {"code": "73560", "modifiers": ["RT"]},
        {"code": "73560", "modifiers": ["LT"]},
        {"code": "36415", "units": 3, "charge": "$30.00"},
    ])
    assert _run(DuplicateCharge(), case) == []


def test_duplicate_normalizes_code_modifier_and_date(make_case):
    case = make_case(bill_lines=[
        {"code": "73560", "modifiers": ["rt", "59"], "date_of_service": "12/05/2026"},
        {"code": " 73560 ", "modifiers": ["59", "RT"], "date_of_service": "2026-12-05"},
    ])
    assert len(_run(DuplicateCharge(), case)) == 1


def test_duplicate_skips_incomplete_lines(make_case):
    case = make_case(bill_lines=[
        {"code": None}, {"code": None},
        {"date_of_service": "garbage"}, {"date_of_service": "garbage"},
        {"code": "85025", "charge": None}, {"code": "85025", "charge": None},
    ])
    assert _run(DuplicateCharge(), case) == []


# totals_dont_add_up

def test_totals_sum_mismatch(make_case):
    case = make_case(
        bill_lines=[{}, {"code": "85025", "charge": "$50.00"}],
        bill_header={"total_charges": "$200.00"},
    )
    (f,) = _run(TotalsDontAddUp(), case)
    assert f.rule_id == "totals_dont_add_up" and f.severity == "medium"
    assert f.dollar_impact == Decimal("50.00")
    assert f.evidence[0] == "bill:bill_header:0" and len(f.evidence) == 3


def test_totals_balance_mismatch(make_case):
    case = make_case(
        bill_lines=[{}],
        bill_header={
            "total_charges": "$100.00", "adjustments": "($20.00)", "payments": "$30.00",
            "balance_due": "$60.00",
        },
    )
    (f,) = _run(TotalsDontAddUp(), case)
    assert f.dollar_impact == Decimal("10.00")


def test_totals_both_fail_larger_difference(make_case):
    case = make_case(
        bill_lines=[{}],
        bill_header={"total_charges": "$130.00", "balance_due": "$100.00"},
    )
    (f,) = _run(TotalsDontAddUp(), case)
    assert f.dollar_impact == Decimal("30.00")


def test_totals_consistent(make_case):
    case = make_case(
        bill_lines=[{}, {"code": "85025", "charge": "$50.00"}],
        bill_header={
            "total_charges": "$150.00", "adjustments": "-$20.00", "payments": "30.00 CR",
            "balance_due": "$100.00",
        },
    )
    assert _run(TotalsDontAddUp(), case) == []


def test_totals_tolerance(make_case):
    case = make_case(bill_lines=[{}], bill_header={"total_charges": "$100.01"})
    assert _run(TotalsDontAddUp(), case) == []


def test_totals_missing_values_skip(make_case):
    case = make_case(bill_lines=[{}], bill_header={})
    assert _run(TotalsDontAddUp(), case) == []
    # balance math needs balance_due as well as total_charges
    case = make_case(bill_lines=[{}], bill_header={"total_charges": "$100.00", "payments": "$5.00"})
    assert _run(TotalsDontAddUp(), case) == []


def test_totals_not_itemized_skips_sum(make_case):
    case = make_case(bill_header={"total_charges": "$500.00"}, is_itemized=False)
    assert _run(TotalsDontAddUp(), case) == []


def test_totals_sum_across_pages(make_case):
    case = make_case(
        bill_lines=[
            {"page": 1, "charge": "$10.00"},
            {"page": 1, "code": "85025", "charge": "$20.00"},
            {"page": 2, "code": "80053", "charge": "$30.00"},
            {"page": 3, "code": "71046", "charge": "$40.00"},
        ],
        bill_header={"page": 3, "total_charges": "$100.00", "balance_due": "$100.00"},
    )
    assert _run(TotalsDontAddUp(), case) == []


# units_outlier

def test_units_outlier_positive(make_case):
    case = make_case(bill_lines=[{"code": "99213", "units": 4, "charge": "$400.00"}])
    (f,) = _run(UnitsOutlier(), case)
    assert f.rule_id == "units_outlier" and f.severity == "medium"
    assert f.dollar_impact == Decimal("300.00")
    assert f.evidence == ["bill:bill_line:0"]


def test_units_within_max_and_unknown_code(make_case):
    case = make_case(bill_lines=[
        {"code": "96372", "units": 4},
        {"code": "00000", "units": 50},
        {"code": None, "units": 9},
        {"code": "99213", "units": None},
    ])
    assert _run(UnitsOutlier(), case) == []


def test_units_outlier_no_max_skipped(make_case):
    from investigator.modules.medical_bill.checks import bill_only

    rows = bill_only._reference()
    assert "99213" in rows and rows["99213"] == 1
    assert "J1100" in rows and "73560" in rows and "96372" in rows and rows["96372"] == 4


# summary_bill_only

def test_summary_bill_only_positive(make_case):
    case = make_case(bill_header={}, is_itemized=False)
    (f,) = _run(SummaryBillOnly(), case)
    assert f.rule_id == "summary_bill_only" and f.severity == "low"
    assert f.dollar_impact is None and f.evidence == ["bill:bill_header:0"]


def test_summary_bill_only_negative(make_case):
    assert _run(SummaryBillOnly(), make_case(bill_header={}, is_itemized=True)) == []
    assert _run(SummaryBillOnly(), make_case(bill_lines=[{}])) == []


# verification discipline

def test_unverified_records_ignored(make_case):
    case = make_case(bill_lines=[{}, {"verified": False}])
    assert _run(DuplicateCharge(), case) == []
    assert [r.id for r in verified_records(case, "bill_line")] == ["bill:bill_line:0"]
    case = make_case(bill_header={"verified": False}, is_itemized=False)
    assert _run(SummaryBillOnly(), case) == []


def test_findings_cite_only_verified(make_case):
    case = make_case(
        bill_lines=[
            {}, {}, {"verified": False},
            {"code": "99213", "units": 5, "charge": "$500.00"},
            {"code": "85025", "verified": False, "charge": "$999.00"},
        ],
        bill_header={"total_charges": "$1.00", "balance_due": "$7.00"},
    )
    findings = []
    for c in medical_bill.checks():
        findings += c.run(case, None)
    assert {f.rule_id for f in findings} >= {"duplicate_charge", "totals_dont_add_up", "units_outlier"}
    for f in findings:
        assert f.evidence
        for rid in f.evidence:
            assert case.record(rid).verified is True


def test_wording_is_neutral(make_case):
    case = make_case(
        bill_lines=[{}, {}, {"units": 9}],
        bill_header={"total_charges": "$1.00"},
    )
    case_s = make_case(bill_header={}, is_itemized=False)
    texts = []
    for c in medical_bill.checks():
        for f in c.run(case, None) + c.run(case_s, None):
            texts.append((f.title + " " + f.explanation).lower())
    assert texts
    for t in texts:
        for bad in ("overcharg", "fraud", "owed", "you will win"):
            assert bad not in t


def test_totals_sum_skipped_when_any_line_unverified(make_case):
    case = make_case(
        bill_lines=[
            {"charge": "$100.00"},
            {"code": "85025", "charge": "$50.00"},
            {"code": "80053", "charge": "$20.00", "verified": False},
        ],
        bill_header={"total_charges": "$170.00", "balance_due": "$170.00"},
    )
    assert _run(TotalsDontAddUp(), case) == []


def test_totals_balance_math_still_runs_when_line_unverified(make_case):
    case = make_case(
        bill_lines=[{}, {"code": "85025", "verified": False}],
        bill_header={"total_charges": "$200.00", "balance_due": "$150.00"},
    )
    (f,) = _run(TotalsDontAddUp(), case)
    assert f.dollar_impact == Decimal("50.00")
    assert all(case.record(i).verified for i in f.evidence)


# duplicate_charge must be backed by repeated printed rows, within one document

def _page_doc(doc_id: str, text: str):
    from pathlib import Path

    from investigator.core.models import Document, Page

    page = Page(doc_id=doc_id, number=1, image_path=Path("p.png"), text=text, text_source="pdf")
    return Document(id=doc_id, path=Path(f"{doc_id}.pdf"), media_type="application/pdf",
                    pages=[page], kind="itemized_bill")


ROW = "03/02/2026 85025 CBC with diff 1 $45.00"
ROW_DATA = dict(date_of_service="03/02/2026", code="85025", modifiers=[], units=1,
                charge="$45.00", adjustment=None, payment=None, line_balance=None)


def _line(doc_id: str, i: int):
    from investigator.core.models import Record, SourceRef

    return Record(id=f"{doc_id}:bill_line:{i}", doc_id=doc_id, type="bill_line", data=dict(ROW_DATA),
                  source=SourceRef(doc_id=doc_id, page=1, source_text=ROW))


def _verified_case(docs, records):
    from investigator.core.models import Case
    from investigator.core.verify import verify_all

    recs = verify_all(records, {d.id: d for d in docs}, medical_bill.money_fields(),
                      line_types=medical_bill.line_record_types())
    assert all(r.verified for r in recs)
    return Case(id="c", module_id="medical_bill", documents=docs, records=recs)


def test_duplicate_single_printed_row_extracted_twice_is_not_flagged():
    doc = _page_doc("d1", f"City Clinic\n{ROW}\n03/02/2026 36415 Venipuncture 1 $15.00\nTotal $60.00")
    case = _verified_case([doc], [_line("d1", 0), _line("d1", 1)])
    assert _run(DuplicateCharge(), case) == []


def test_duplicate_printed_twice_is_flagged():
    doc = _page_doc("d1", f"City Clinic\n{ROW}\n{ROW}\nTotal $90.00")
    case = _verified_case([doc], [_line("d1", 0), _line("d1", 1)])
    (f,) = _run(DuplicateCharge(), case)
    assert f.evidence == ["d1:bill_line:0", "d1:bill_line:1"]


def test_duplicate_three_records_two_printed_rows_not_flagged():
    doc = _page_doc("d1", f"City Clinic\n{ROW}\n{ROW}\nTotal $90.00")
    case = _verified_case([doc], [_line("d1", 0), _line("d1", 1), _line("d1", 2)])
    assert _run(DuplicateCharge(), case) == []


def test_duplicate_same_bill_uploaded_twice_is_not_flagged():
    text = f"City Clinic\n{ROW}\nTotal $45.00"
    docs = [_page_doc("d1", text), _page_doc("d2", text)]
    case = _verified_case(docs, [_line("d1", 0), _line("d2", 0)])
    assert _run(DuplicateCharge(), case) == []
