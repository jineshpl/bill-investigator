from pathlib import Path

from investigator.core.classify import classify
from investigator.core.models import Document
from tests.fakes import ClassifyBackend

DOC = Document(id="d", path=Path("d.pdf"), media_type="application/pdf", pages=[])
KINDS = ["eob", "itemized_bill"]


def test_classify_known_kind():
    b = ClassifyBackend("eob")
    kind, usage = classify(DOC, b, KINDS)
    assert kind == "eob"
    assert usage.input_tokens == 3
    instructions, effort = b.calls[0]
    assert effort == "low"
    assert "eob" in instructions and "itemized_bill" in instructions
    assert "unrecognized" in instructions


def test_classify_coerces_unknown():
    kind, _ = classify(DOC, ClassifyBackend("menu"), KINDS)
    assert kind == "unrecognized"


def test_classify_model_says_unrecognized():
    assert classify(DOC, ClassifyBackend("unrecognized"), KINDS)[0] == "unrecognized"


def test_classify_matches_kind_case_insensitively():
    assert classify(DOC, ClassifyBackend(" EOB "), KINDS)[0] == "eob"
    assert classify(DOC, ClassifyBackend("Itemized_Bill"), KINDS)[0] == "itemized_bill"
