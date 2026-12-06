import pytest

from investigator.modules.medical_bill.checks.upcoding import (
    BANNED_TERMS,
    PossibleUpcoding,
    build_judgement_doc,
)
from investigator.modules.medical_bill.schemas import UpcodingJudgement
from tests.fakes import CannedExtractBackend


def test_upcoding_skips_without_em_codes(make_case):
    case = make_case(bill_lines=[{"code": "36415", "description": "Blood draw"}])
    backend = CannedExtractBackend(UpcodingJudgement(concern=True, reason="x"))
    assert PossibleUpcoding().run(case, backend) == []
    assert backend.calls == []


def test_upcoding_ignores_unverified_em_lines(make_case):
    case = make_case(bill_lines=[{"code": "99215", "verified": False}])
    backend = CannedExtractBackend(UpcodingJudgement(concern=True, reason="x"))
    assert PossibleUpcoding().run(case, backend) == []
    assert backend.calls == []


def test_upcoding_wording(make_case):
    case = make_case(
        bill_lines=[
            {"code": "99215", "description": "Office visit, high complexity", "charge": "$300.00"},
            {"code": "99213", "date_of_service": "01/02/2027", "charge": "$100.00"},
        ]
    )
    backend = CannedExtractBackend(UpcodingJudgement(concern=True, reason="Level 5 for a short visit."))
    findings = PossibleUpcoding().run(case, backend)
    assert len(findings) == 1
    f = findings[0]
    assert f.title.startswith("Worth asking about:")
    text = (f.title + f.explanation).lower()
    assert not [t for t in BANNED_TERMS if t in text]
    assert f.severity == "low" and f.confidence == "model_judged" and f.dollar_impact is None
    assert f.evidence == ["bill:bill_line:0", "bill:bill_line:1"]
    schema, _instr, effort = backend.calls[0]
    assert schema is UpcodingJudgement and effort == "high"


def test_upcoding_no_concern_no_finding(make_case):
    case = make_case(bill_lines=[{"code": "99213"}])
    backend = CannedExtractBackend(UpcodingJudgement(concern=False, reason="fine"))
    assert PossibleUpcoding().run(case, backend) == []
    assert len(backend.calls) == 1


def test_judgement_input_lists_em_lines_and_same_day_context(make_case):
    case = make_case(
        bill_lines=[
            {"code": "99214", "description": "Office visit", "units": 1, "charge": "$150.00"},
            {"code": "93000", "description": "ECG tracing", "charge": "$40.00"},
            {"code": "93000", "description": "Other day ECG", "date_of_service": "01/09/2027"},
            {"code": "80053", "description": "Unverified panel", "verified": False},
        ]
    )
    doc = build_judgement_doc([r for r in case.records if r.verified])
    assert doc.media_type == "text/plain" and doc.id == "upcoding"
    text = doc.pages[0].text
    assert "99214" in text and "Office visit" in text and "$150.00" in text and "12/05/2026" in text
    assert "ECG tracing" in text
    assert "Other day ECG" not in text and "Unverified panel" not in text


def test_upcoding_accusatory_reason_is_replaced(make_case):
    case = make_case(bill_lines=[{"code": "99215"}])
    reason = "The provider fraudulently upcoded and overcharged you"
    backend = CannedExtractBackend(UpcodingJudgement(concern=True, reason=reason))
    (f,) = PossibleUpcoding().run(case, backend)
    text = (f.title + " " + f.explanation).lower()
    assert not [t for t in BANNED_TERMS if t in text]
    assert f.title.startswith("Worth asking about:")


def test_judgement_no_context_for_undated_em_line(make_case):
    case = make_case(
        bill_lines=[
            {"code": "99213", "date_of_service": "n/a"},
            {"code": "93000", "description": "Undated ECG", "date_of_service": "n/a"},
        ]
    )
    doc = build_judgement_doc([r for r in case.records if r.verified])
    assert "Undated ECG" not in doc.pages[0].text


@pytest.mark.parametrize("word", ["Excessive", "INFLATED", "improper", "Unjustified",
                                  "overbilled", "abuse"])
def test_upcoding_more_loaded_words_are_replaced(make_case, word):
    case = make_case(bill_lines=[{"code": "99215"}])
    reason = f"The level billed looks {word} for a five minute visit."
    backend = CannedExtractBackend(UpcodingJudgement(concern=True, reason=reason))
    (f,) = PossibleUpcoding().run(case, backend)
    assert word.lower() not in f.explanation.lower()
