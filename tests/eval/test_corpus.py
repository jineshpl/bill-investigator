"""The eval corpus: every case loads, groups match the plan, and the labels
agree with the deterministic checks when run on a perfect extraction."""
from collections import Counter
from pathlib import Path

import pytest

from investigator.eval.oracle import oracle_case
from investigator.eval.spec import CaseSpec, load_case
from investigator.modules.medical_bill.module import medical_bill

CORPUS = Path(__file__).resolve().parents[2] / "eval_cases" / "medical_bill"
PATHS = sorted(CORPUS.glob("*.yaml"))
DETERMINISTIC = {c.id for c in medical_bill.checks() if c.kind == "deterministic"}


def _group(spec: CaseSpec) -> str:
    if spec.variant == "photo":
        return "photo"
    if spec.id.startswith("upcoding-"):
        return "upcoding_bait"
    rules = set(spec.planted)
    if not rules:
        return "clean"
    return "one_error" if len(rules) == 1 else "multi_error"


def test_corpus_valid():
    specs = [load_case(p) for p in PATHS]
    assert len(specs) == len({s.id for s in specs}), "duplicate case ids"
    for p, s in zip(PATHS, specs):
        assert p.stem == s.id
        expected = {f.rule_id for f in s.expected_findings}
        for rule in s.planted:
            assert rule in expected, f"{s.id}: planted {rule} has no expected finding"
    counts = Counter(_group(s) for s in specs)
    assert counts == {
        "clean": 6, "one_error": 14, "multi_error": 4, "upcoding_bait": 2, "photo": 4,
    }
    one = Counter(s.planted[0] for s in specs if _group(s) == "one_error")
    assert len(one) == 7 and set(one.values()) == {2}
    assert {r for r in one} == DETERMINISTIC
    for s in specs:
        if s.variant == "photo":
            assert len(s.lines) <= 25
            assert s.id.startswith("photo-")
    assert any(len(s.lines) == 40 for s in specs if _group(s) == "clean")
    denied = [s for s in specs if _group(s) == "multi_error"
              and any(ln.plan_paid == 0 and ln.not_covered for ln in s.lines)]
    assert any(_group(s) == "clean" and any(ln.plan_paid == 0 for ln in s.lines) for s in specs), \
        "a clean case must include a denied (plan_paid 0) line"
    assert denied, "a multi-error case must include a denied line"


@pytest.mark.parametrize("path", PATHS, ids=lambda p: p.stem)
def test_oracle_matches_expected_findings(path):
    spec = load_case(path)
    case = oracle_case(spec)
    assert all(r.verified for r in case.records)
    produced = []
    for check in medical_bill.checks():
        if check.kind == "deterministic":
            produced += check.run(case, None)
    remaining = list(produced)
    missing = []
    for exp in spec.expected_findings:
        if exp.rule_id not in DETERMINISTIC:
            continue
        for f in remaining:
            codes = {case.record(e).data.get("code") for e in f.evidence}
            if f.rule_id == exp.rule_id and set(exp.codes) <= codes:
                remaining.remove(f)
                break
        else:
            missing.append(exp)
    assert not missing, f"{spec.id}: expected but not produced: {missing}"
    assert not remaining, (
        f"{spec.id}: unexpected findings: {[(f.rule_id, f.evidence) for f in remaining]}"
    )
