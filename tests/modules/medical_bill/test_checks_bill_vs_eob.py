from __future__ import annotations

from decimal import Decimal

from investigator.modules.medical_bill.checks import (
    BilledNotOnEob,
    BillEobAmountMismatch,
    PaymentNotCredited,
)
from investigator.modules.medical_bill.module import medical_bill

ALL = [BillEobAmountMismatch, BilledNotOnEob, PaymentNotCredited]


def _run_all(case):
    out = []
    for cls in ALL:
        out += cls().run(case, None)
    return out


def _rule(case, cls):
    return cls().run(case, None)


def test_check_metadata():
    for cls, rid in [
        (BillEobAmountMismatch, "bill_eob_amount_mismatch"),
        (BilledNotOnEob, "billed_not_on_eob"),
        (PaymentNotCredited, "payment_not_credited"),
    ]:
        assert cls.id == rid and cls.kind == "deterministic"
    types = [type(c) for c in medical_bill.checks()]
    for cls in ALL:
        assert cls in types


# --- bill_eob_amount_mismatch ---------------------------------------------

def test_claim_level_mismatch(make_case):
    case = make_case(
        bill_header={"balance_due": "$150.00"},
        eob_header={"total_patient_responsibility": "$100.00"},
    )
    [f] = _rule(case, BillEobAmountMismatch)
    assert f.rule_id == "bill_eob_amount_mismatch"
    assert f.severity == "high"
    assert f.dollar_impact == Decimal("50.00")
    assert set(f.evidence) == {"bill:bill_header:0", "eob:eob_header:0"}


def test_claim_level_within_tolerance_and_lower_balance_clean(make_case):
    for bal in ("$100.01", "$100.00", "$40.00"):
        case = make_case(
            bill_header={"balance_due": bal},
            eob_header={"total_patient_responsibility": "$100.00"},
        )
        assert _rule(case, BillEobAmountMismatch) == []


def test_claim_level_skipped_when_unverified_or_unparseable(make_case):
    for bh, eh in [
        ({"balance_due": "$150.00", "verified": False}, {"total_patient_responsibility": "$100.00"}),
        ({"balance_due": "$150.00"}, {"total_patient_responsibility": "$100.00", "verified": False}),
        ({"balance_due": "$150.00"}, {"total_patient_responsibility": None}),
        ({"balance_due": "junk"}, {"total_patient_responsibility": "$100.00"}),
    ]:
        assert _rule(make_case(bill_header=bh, eob_header=eh), BillEobAmountMismatch) == []


def test_line_level_mismatch(make_case):
    case = make_case(
        bill_lines=[{"line_balance": "$80.00"}],
        eob_lines=[{"patient_responsibility": "$30.00"}],
    )
    [f] = _rule(case, BillEobAmountMismatch)
    assert f.dollar_impact == Decimal("50.00")
    assert set(f.evidence) == {"bill:bill_line:0", "eob:eob_line:0"}


def test_line_level_only_when_line_balance_present(make_case):
    case = make_case(
        bill_lines=[{"line_balance": None}],
        eob_lines=[{"patient_responsibility": "$30.00"}],
    )
    assert _rule(case, BillEobAmountMismatch) == []
    case = make_case(
        bill_lines=[{"line_balance": "$80.00"}],
        eob_lines=[{"patient_responsibility": None}],
    )
    assert _rule(case, BillEobAmountMismatch) == []


def test_line_level_matching_balance_clean(make_case):
    case = make_case(
        bill_lines=[{"line_balance": "$30.00"}],
        eob_lines=[{"patient_responsibility": "$30.00"}],
    )
    assert _rule(case, BillEobAmountMismatch) == []


def test_line_level_skipped_when_either_record_unverified(make_case):
    for b, e in [({"verified": False}, {}), ({}, {"verified": False})]:
        case = make_case(
            bill_lines=[{"line_balance": "$80.00", **b}],
            eob_lines=[{"patient_responsibility": "$30.00", **e}],
        )
        assert _rule(case, BillEobAmountMismatch) == []


def test_unverified_eob_line_still_pairs_correctly(make_case):
    # The unverified EOB line is the true match; the verified one must not be
    # paired with the bill line in its place.
    case = make_case(
        bill_lines=[{"code": "99213", "line_balance": "$80.00"}],
        eob_lines=[
            {"code": "99213", "patient_responsibility": "$30.00", "verified": False},
            {"code": "85025", "patient_responsibility": "$5.00"},
        ],
    )
    assert _rule(case, BillEobAmountMismatch) == []


def test_claim_and_line_level_both_emitted(make_case):
    case = make_case(
        bill_lines=[{"line_balance": "$80.00"}],
        bill_header={"balance_due": "$80.00"},
        eob_lines=[{"patient_responsibility": "$30.00"}],
        eob_header={"total_patient_responsibility": "$30.00"},
    )
    fs = _rule(case, BillEobAmountMismatch)
    assert len(fs) == 2
    assert {tuple(sorted(f.evidence)) for f in fs} == {
        ("bill:bill_header:0", "eob:eob_header:0"),
        ("bill:bill_line:0", "eob:eob_line:0"),
    }


# --- billed_not_on_eob ------------------------------------------------------

def test_billed_not_on_eob(make_case):
    case = make_case(
        bill_lines=[{}, {"code": "85025", "charge": "$40.00"}],
        eob_lines=[{}],
        eob_header={},
    )
    [f] = _rule(case, BilledNotOnEob)
    assert f.rule_id == "billed_not_on_eob"
    assert f.severity == "medium"
    assert f.dollar_impact == Decimal("40.00")
    assert f.evidence == ["bill:bill_line:1"]


def test_billed_not_on_eob_all_matched_clean(make_case):
    case = make_case(bill_lines=[{}], eob_lines=[{}], eob_header={})
    assert _rule(case, BilledNotOnEob) == []


def test_billed_not_on_eob_skipped_when_any_eob_line_unverified(make_case):
    case = make_case(
        bill_lines=[{}, {"code": "85025"}],
        eob_lines=[{}, {"code": "85025", "verified": False}],
        eob_header={},
    )
    assert _rule(case, BilledNotOnEob) == []


def test_billed_not_on_eob_skipped_when_bill_line_unverified(make_case):
    case = make_case(
        bill_lines=[{"code": "85025", "verified": False}],
        eob_lines=[{}],
        eob_header={},
    )
    assert _rule(case, BilledNotOnEob) == []


def test_billed_not_on_eob_needs_eob_document(make_case):
    case = make_case(bill_lines=[{}], bill_header={})
    assert _rule(case, BilledNotOnEob) == []


def test_billed_not_on_eob_header_only_eob_is_silent(make_case):
    case = make_case(bill_lines=[{}], eob_header={})
    assert _rule(case, BilledNotOnEob) == []


def test_split_bill_lines_against_one_eob_line_silent(make_case):
    case = make_case(bill_lines=[{}, {}], eob_lines=[{"billed": "$200.00"}], eob_header={})
    assert _rule(case, BilledNotOnEob) == []


def test_unparseable_bill_date_silent(make_case):
    case = make_case(
        bill_lines=[{"code": "85025", "date_of_service": "sometime"}],
        eob_lines=[{}],
        eob_header={},
    )
    assert _rule(case, BilledNotOnEob) == []


def test_eob_split_across_lines_no_line_level_mismatch(make_case):
    case = make_case(
        bill_lines=[{"line_balance": "$80.00"}],
        eob_lines=[
            {"patient_responsibility": "$40.00"},
            {"patient_responsibility": "$40.00"},
        ],
    )
    assert _rule(case, BillEobAmountMismatch) == []


def test_bill_lines_aggregated_no_line_level_mismatch(make_case):
    case = make_case(
        bill_lines=[{"line_balance": "$80.00"}, {"line_balance": "$80.00"}],
        eob_lines=[{"patient_responsibility": "$80.00"}],
    )
    assert _rule(case, BillEobAmountMismatch) == []


def test_multiple_eob_headers_silent(make_case):
    case = make_case(
        bill_header={"balance_due": "$150.00", "payments": "$0.00"},
        eob_header={"total_patient_responsibility": "$100.00", "total_plan_paid": "$200.00"},
    )
    extra = case.record("eob:eob_header:0").model_copy(update={"id": "eob:eob_header:1"})
    case.records.append(extra)
    assert _run_all(case) == []


def test_multiple_bill_headers_silent(make_case):
    case = make_case(
        bill_header={"balance_due": "$150.00", "payments": "$0.00"},
        eob_header={"total_patient_responsibility": "$100.00", "total_plan_paid": "$200.00"},
    )
    case.records.append(case.record("bill:bill_header:0").model_copy(update={"id": "bill:bill_header:1"}))
    assert _run_all(case) == []


def test_denied_and_paid_lines_together_clean(make_case):
    case = make_case(
        bill_lines=[
            {"code": "99213", "charge": "$250.00", "line_balance": "$250.00"},
            {"code": "85025", "charge": "$100.00", "line_balance": "$20.00"},
        ],
        bill_header={"payments": "$80.00", "balance_due": "$270.00"},
        eob_lines=[
            {"code": "99213", "billed": "$250.00", "plan_paid": "$0.00",
             "not_covered": "$250.00", "patient_responsibility": "$250.00"},
            {"code": "85025", "billed": "$100.00", "plan_paid": "$80.00",
             "patient_responsibility": "$20.00"},
        ],
        eob_header={"total_plan_paid": "$80.00", "total_patient_responsibility": "$270.00"},
    )
    assert _run_all(case) == []


# --- payment_not_credited ---------------------------------------------------

def test_payment_not_credited(make_case):
    case = make_case(
        bill_header={"payments": "$20.00", "adjustments": "($30.00)"},
        eob_header={"total_plan_paid": "$200.00"},
    )
    [f] = _rule(case, PaymentNotCredited)
    assert f.rule_id == "payment_not_credited"
    assert f.severity == "high"
    assert f.dollar_impact == Decimal("150.00")
    assert set(f.evidence) == {"bill:bill_header:0", "eob:eob_header:0"}


def test_payment_credited_clean(make_case):
    for pay, adj in [("$200.00", None), ("-$150.00", "$50.00"), ("$199.995", None)]:
        case = make_case(
            bill_header={"payments": pay, "adjustments": adj},
            eob_header={"total_plan_paid": "$200.00"},
        )
        assert _rule(case, PaymentNotCredited) == []


def test_payment_not_credited_requires_payments_field(make_case):
    case = make_case(
        bill_header={"payments": None, "adjustments": None},
        eob_header={"total_plan_paid": "$200.00"},
    )
    assert _rule(case, PaymentNotCredited) == []


def test_payment_not_credited_skipped_when_header_unverified(make_case):
    for bh, eh in [({"verified": False}, {}), ({}, {"verified": False})]:
        case = make_case(
            bill_header={"payments": "$0.00", **bh},
            eob_header={"total_plan_paid": "$200.00", **eh},
        )
        assert _rule(case, PaymentNotCredited) == []


def test_denied_line_no_payment_finding(make_case):
    case = make_case(
        bill_lines=[{"charge": "$250.00", "line_balance": "$250.00"}],
        bill_header={"payments": "$0.00", "balance_due": "$250.00"},
        eob_lines=[
            {
                "billed": "$250.00",
                "plan_paid": "$0.00",
                "not_covered": "$250.00",
                "patient_responsibility": "$250.00",
            }
        ],
        eob_header={"total_plan_paid": "$0.00", "total_patient_responsibility": "$250.00"},
    )
    assert _rule(case, PaymentNotCredited) == []
    assert _run_all(case) == []


# --- cross-cutting ------------------------------------------------------------

def test_no_eob_document_skips_comparisons(make_case):
    case = make_case(
        bill_lines=[{"line_balance": "$80.00"}],
        bill_header={"balance_due": "$80.00", "payments": "$0.00"},
    )
    assert _run_all(case) == []


def test_clean_case_zero_findings(make_case):
    case = make_case(
        bill_lines=[{"line_balance": "$30.00"}],
        bill_header={"balance_due": "$30.00", "payments": "$70.00"},
        eob_lines=[{"plan_paid": "$70.00", "patient_responsibility": "$30.00"}],
        eob_header={"total_plan_paid": "$70.00", "total_patient_responsibility": "$30.00"},
    )
    assert _run_all(case) == []


def test_evidence_verified_and_wording_neutral(make_case):
    case = make_case(
        bill_lines=[{"line_balance": "$80.00"}, {"code": "85025", "verified": False}],
        bill_header={"balance_due": "$150.00", "payments": "$0.00"},
        eob_lines=[{"patient_responsibility": "$30.00"}],
        eob_header={"total_patient_responsibility": "$30.00", "total_plan_paid": "$70.00"},
    )
    findings = _run_all(case)
    assert {f.rule_id for f in findings} == {"bill_eob_amount_mismatch", "payment_not_credited"}
    for f in findings:
        assert f.evidence and f.confidence == "deterministic"
        for rid in f.evidence:
            assert case.record(rid).verified is True
        text = (f.title + " " + f.explanation).lower()
        for bad in ("overcharg", "fraud", "owed", "you will win", "you are owed"):
            assert bad not in text
