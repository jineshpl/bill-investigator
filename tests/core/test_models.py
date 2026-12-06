from decimal import Decimal

import pytest
from pydantic import ValidationError

from investigator.core.models import Case, Finding, Record, SourceRef, Usage


def test_finding_requires_evidence():
    with pytest.raises(ValidationError):
        Finding(rule_id="x", severity="low", title="t", explanation="e",
                dollar_impact=None, evidence=[], confidence="deterministic")


def test_usage_adds():
    assert (Usage(input_tokens=1, cost_usd=Decimal("0.1")) + Usage(input_tokens=2, cost_usd=Decimal("0.2"))) \
        == Usage(input_tokens=3, cost_usd=Decimal("0.3"))


def test_case_defaults_and_record_lookup():
    case = Case(id="c1", module_id=None, documents=[])
    assert case.records == [] and case.findings == [] and case.usage == Usage()
    rec = Record(id="r1", doc_id="d1", type="bill_line", data={"amount": "$1.00"},
                 source=SourceRef(doc_id="d1", page=1, source_text="x"))
    assert rec.verified is False and rec.verify_note is None
    case.records.append(rec)
    assert case.record("r1") is rec
    with pytest.raises(KeyError):
        case.record("nope")
