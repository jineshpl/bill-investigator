from decimal import Decimal

import pytest

from investigator.core.models import Case, Finding, Record, SourceRef, Usage
from investigator.eval.metrics import CaseScore, aggregate, match_findings, score_case
from investigator.eval.spec import CaseSpec, ExpectedFinding, LineSpec, ProviderSpec

PROVIDER = ProviderSpec(name="Clinic", account_number="A1", statement_date="2025-01-31")


def _spec(id_="c1", variant="clean_pdf", planted=(), expected=(), lines=None, style="itemized"):
    lines = lines if lines is not None else [
        LineSpec(date="2025-01-05", code="99213", modifiers=["25", "59"],
                 description="Visit", charge=Decimal("100.00")),
    ]
    return CaseSpec(
        id=id_, variant=variant, bill_style=style, provider=PROVIDER, payer="P", lines=lines,
        planted=list(planted),
        expected_findings=[ExpectedFinding(rule_id=r, codes=list(c)) for r, c in expected],
    )


def _rec(id_, code, verified=True, type_="bill_line", **data):
    return Record(id=id_, doc_id="bill", type=type_, data={"code": code, **data},
                  source=SourceRef(doc_id="bill", page=1, source_text="x"), verified=verified)


def _finding(rule, evidence, kind="deterministic"):
    return Finding(rule_id=rule, severity="medium", title="t", explanation="e",
                   dollar_impact=None, evidence=evidence, confidence=kind)


def _case(records=(), findings=()):
    return Case(id="c1", module_id="medical_bill", documents=[], records=list(records),
                findings=list(findings))


def test_tp_requires_matching_codes():
    spec = _spec(planted=["duplicate_charge"], expected=[("duplicate_charge", ["99213"])])
    case = _case([_rec("r1", "80053")], [_finding("duplicate_charge", ["r1"])])
    s = score_case(spec, case)
    assert s.tp.get("duplicate_charge", 0) == 0
    assert s.fp["duplicate_charge"] == 1
    assert s.fn["duplicate_charge"] == 1


def test_tp_when_codes_subset():
    spec = _spec(planted=["duplicate_charge"], expected=[("duplicate_charge", ["99213"])])
    case = _case([_rec("r1", "99213"), _rec("r2", "80053")],
                 [_finding("duplicate_charge", ["r1", "r2"])])
    tp, fp, fn = match_findings(spec.expected_findings, case.findings, case)
    assert (dict(tp), dict(fp), dict(fn)) == ({"duplicate_charge": 1}, {}, {})


def test_expected_used_once():
    spec = _spec(planted=["duplicate_charge"], expected=[("duplicate_charge", ["99213"])])
    case = _case([_rec("r1", "99213")], [_finding("duplicate_charge", ["r1"])] * 2)
    s = score_case(spec, case)
    assert s.tp["duplicate_charge"] == 1 and s.fp["duplicate_charge"] == 1


def test_citations_counted():
    spec = _spec()
    case = _case([_rec("r1", "1"), _rec("r2", "2", verified=False)],
                 [_finding("duplicate_charge", ["r1", "r2"])])
    s = score_case(spec, case)
    assert (s.citations_total, s.citations_verified) == (2, 1)


def test_extraction_triples_normalized():
    spec = _spec(lines=[
        LineSpec(date="2025-01-05", code="99213", modifiers=["25", "59"], description="v",
                 charge=Decimal("100.00")),
        LineSpec(date="2025-01-06", code="80053", description="v", charge=Decimal("20.00")),
    ])
    recs = [
        _rec("r1", "99213", type_="bill_line", date_of_service="01/05/2025",
             modifiers=["59", "25"], charge="$100.00"),
        _rec("r2", "80053", verified=False, type_="bill_line", date_of_service="01/06/2025",
             modifiers=[], charge="$21.00"),
    ]
    s = score_case(spec, _case(recs))
    assert (s.extraction.tp, s.extraction.predicted, s.extraction.expected) == (1, 2, 2)


def test_extraction_skipped_for_summary():
    assert score_case(_spec(style="summary"), _case()).extraction is None


def _score(tp=None, fp=None, fn=None, cit=(0, 0), seconds=1.0, cost="0.10", error=None):
    return CaseScore(
        case_id="x", tp=tp or {}, fp=fp or {}, fn=fn or {},
        citations_total=cit[0], citations_verified=cit[1],
        usage=Usage(cost_usd=Decimal(cost)), seconds=seconds, error=error,
    )


RULES = {"duplicate_charge", "totals_dont_add_up"}


def _perfect_pair(i, variant="clean_pdf"):
    spec = _spec(f"p{i}", variant, ["duplicate_charge"], [("duplicate_charge", ["1"])])
    return spec, _score(tp={"duplicate_charge": 1}, cit=(2, 2))


def test_precision_recall_math():
    pairs = [
        (_spec("a", planted=["duplicate_charge"]), _score(tp={"duplicate_charge": 3})),
        (_spec("b"), _score(fp={"duplicate_charge": 1}, fn={"duplicate_charge": 1})),
        (_spec("c", variant="photo"), _score(fn={"duplicate_charge": 2})),
    ]
    rep = aggregate(pairs, rules=RULES, filtered=True)
    clean = rep.rules["duplicate_charge"]["clean_pdf"]
    assert (clean.tp, clean.fp, clean.fn) == (3, 1, 1)
    assert clean.precision == pytest.approx(0.75) and clean.recall == pytest.approx(0.75)
    photo = rep.rules["duplicate_charge"]["photo"]
    assert photo.precision is None and photo.recall == 0.0
    assert rep.rules["totals_dont_add_up"]["clean_pdf"].precision is None
    assert rep.total_cost == Decimal("0.30") and rep.mean_cost == Decimal("0.10")
    assert rep.mean_seconds == 1.0
    assert rep.gates["deterministic_precision"] is False
    assert rep.gates["deterministic_recall"] is False


def _passing_pairs():
    return [_perfect_pair(1), (_spec("clean1"), _score(cit=(0, 0)))]


def test_gates_pass_on_perfect():
    rep = aggregate(_passing_pairs(), rules=RULES, filtered=True)
    assert rep.passed and all(v is not False for v in rep.gates.values())


def test_gate_fails_on_clean_case_fp():
    pairs = _passing_pairs() + [(_spec("clean2"), _score(fp={"duplicate_charge": 1}))]
    rep = aggregate(pairs, rules=RULES, filtered=True)
    assert rep.gates["clean_zero_fp"] is False
    assert rep.passed is False


def test_model_judged_fp_on_clean_not_gated():
    pairs = _passing_pairs() + [(_spec("clean2"), _score(fp={"possible_upcoding": 1}))]
    assert aggregate(pairs, rules=RULES, filtered=True).passed is True


def test_photo_not_gated():
    pairs = _passing_pairs() + [
        (_spec("ph", "photo", ["duplicate_charge"], [("duplicate_charge", ["1"])]),
         _score(fn={"duplicate_charge": 1}, fp={"duplicate_charge": 4}, cit=(3, 0),
                error="boom")),
    ]
    rep = aggregate(pairs, rules=RULES, filtered=True)
    assert rep.passed is True


def test_citation_gate():
    pairs = _passing_pairs() + [(_spec("clean2"), _score(cit=(3, 2)))]
    rep = aggregate(pairs, rules=RULES, filtered=True)
    assert rep.gates["citations"] is False and rep.passed is False


def test_error_in_clean_case_fails():
    pairs = _passing_pairs() + [(_spec("clean2"), _score(error="CacheMiss: nope"))]
    rep = aggregate(pairs, rules=RULES, filtered=True)
    assert rep.passed is False
    assert rep.errors == {"clean2": "CacheMiss: nope"}


def test_report_json_decimals_are_strings():
    rep = aggregate(_passing_pairs(), rules=RULES, filtered=True)
    data = rep.model_dump(mode="json")
    assert data["total_cost"] == "0.20"


def test_dangling_evidence_fails_citation_gate():
    case = _case([_rec("r1", "1")], [_finding("duplicate_charge", ["r1", "ghost"])])
    sc = score_case(_spec(), case)
    assert (sc.citations_total, sc.citations_verified) == (2, 1)
    rep = aggregate([(_spec(), sc)], rules=RULES, filtered=True)
    assert rep.gates["citations"] is False


def test_empty_input_fails():
    rep = aggregate([], rules=RULES, filtered=True)
    assert rep.gates["has_clean_cases"] is False and rep.passed is False


def test_photo_only_fails():
    pair = (_spec("ph", "photo", ["duplicate_charge"], [("duplicate_charge", ["1"])]),
            _score(tp={"duplicate_charge": 1}))
    assert aggregate([pair], rules=RULES, filtered=True).passed is False


def test_rule_coverage_hole_fails_unfiltered():
    rep = aggregate(_passing_pairs(), rules=RULES)  # totals_dont_add_up never expected
    assert rep.gates["rule_coverage"] is False and rep.passed is False


def test_rule_coverage_full_passes_and_filtered_is_na():
    pairs = _passing_pairs() + [
        (_spec("p2", planted=["totals_dont_add_up"], expected=[("totals_dont_add_up", [])]),
         _score(tp={"totals_dont_add_up": 1}, cit=(1, 1)))]
    assert aggregate(pairs, rules=RULES).passed is True
    rep = aggregate(_passing_pairs(), rules=RULES, filtered=True)
    assert rep.gates["rule_coverage"] is None and rep.passed is True


def test_computed_precision_recall_in_json():
    rep = aggregate([(_spec("a", planted=["duplicate_charge"]),
                      _score(tp={"duplicate_charge": 3}, fp={"duplicate_charge": 1}))],
                    rules={"duplicate_charge"}, filtered=True)
    d = rep.model_dump(mode="json")["rules"]["duplicate_charge"]["clean_pdf"]
    assert d["precision"] == 0.75 and d["recall"] == 1.0
