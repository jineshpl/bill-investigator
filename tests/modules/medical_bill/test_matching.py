from __future__ import annotations

import logging

from investigator.core.models import Record, SourceRef
from investigator.modules.medical_bill.matching import match_lines, parse_date


def _bill(
    id: str, code: str | None = "73560", mods: list[str] | None = None,
    date: str = "12/05/2026", charge: str = "$250.00",
) -> Record:
    return Record(
        id=id, doc_id="b", type="bill_line",
        data={"date_of_service": date, "code": code, "modifiers": mods or [], "charge": charge},
        source=SourceRef(doc_id="b", page=1, source_text="x"),
    )


def _eob(
    id: str, code: str | None = "73560", mods: list[str] | None = None,
    date: str = "2026-12-05", billed: str = "$250.00", **extra: str,
) -> Record:
    data = {"date_of_service": date, "code": code, "modifiers": mods or [], "billed": billed}
    data.update(extra)
    return Record(
        id=id, doc_id="e", type="eob_line", data=data,
        source=SourceRef(doc_id="e", page=1, source_text="x"),
    )


def test_parse_date_formats():
    assert parse_date("12/05/2026") == parse_date("2026-12-05") == parse_date("12/05/26")
    assert parse_date("garbage") is None


def test_match_by_date_code():
    m = match_lines([_bill("b1")], [_eob("e1")])
    assert m[0].eob is not None and m[0].eob.id == "e1"
    assert m[0].method == "date_code"


def test_fallback_by_amount_when_code_missing(caplog):
    with caplog.at_level(logging.WARNING):
        m = match_lines([_bill("b1", code=None)], [_eob("e1", code=None)])
    assert m[0].method == "date_amount" and m[0].eob.id == "e1"
    assert any("b1" in r.message and "e1" in r.message for r in caplog.records)


def test_one_to_one():
    m = match_lines([_bill("b1"), _bill("b2")], [_eob("e1")])
    assert [x.method for x in m] == ["date_code", "none"]
    assert m[1].eob is None


def test_modifiers_distinguish():
    bills = [_bill("b1", mods=["RT"]), _bill("b2", mods=["LT"])]
    eobs = [_eob("e1", mods=["LT"]), _eob("e2", mods=["rt"])]
    m = match_lines(bills, eobs)
    assert m[0].eob.id == "e2" and m[1].eob.id == "e1"


def test_denied_line_still_matches():
    eob = _eob("e1", plan_paid="$0.00", not_covered="$250.00")
    m = match_lines([_bill("b1")], [eob])
    assert m[0].method == "date_code" and m[0].eob.id == "e1"


def test_unparseable_date_or_amount_no_match():
    assert match_lines([_bill("b1", date="??")], [_eob("e1")])[0].method == "none"
    assert match_lines([_bill("b1", code=None, charge="n/a")], [_eob("e1", code=None)])[0].method == "none"


def test_conflicting_codes_or_modifiers_never_fall_back():
    m = match_lines([_bill("b1", mods=["RT"])], [_eob("e1", mods=["LT"])])
    assert m[0].method == "none" and m[0].eob is None
    m = match_lines([_bill("b1", code="73560")], [_eob("e1", code="99213")])
    assert m[0].method == "none"


def test_date_code_pass_runs_before_fallback():
    m = match_lines([_bill("b1", code=None), _bill("b2")], [_eob("e1")])
    assert m[0].method == "none" and m[0].eob is None
    assert m[1].method == "date_code" and m[1].eob.id == "e1"
