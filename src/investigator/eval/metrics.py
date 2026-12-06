"""Eval scoring: finding matching, per-case scores, aggregation and gates."""
from __future__ import annotations

from collections import Counter
from decimal import Decimal

from pydantic import BaseModel, Field, computed_field

from investigator.core.models import Case, Finding, Usage
from investigator.core.money import parse_money
from investigator.eval.spec import CaseSpec, ExpectedFinding
from investigator.modules.medical_bill.matching import parse_date

PRECISION_MIN = 0.95
RECALL_MIN = 0.90
GATED_VARIANT = "clean_pdf"


def pair_findings(
    expected: list[ExpectedFinding], findings: list[Finding], case: Case
) -> tuple[list[Finding], list[Finding], list[ExpectedFinding]]:
    """Greedy one-to-one matching. Returns (true positives, false positives, false negatives).

    A finding matches an unused expected finding with the same rule_id whose codes
    are a subset of the codes on the finding's evidence records.
    """
    unused = list(expected)
    tps: list[Finding] = []
    fps: list[Finding] = []
    for f in findings:
        codes = set()
        for rid in f.evidence:
            try:
                codes.add(case.record(rid).data.get("code"))
            except KeyError:
                pass
        for exp in unused:
            if f.rule_id == exp.rule_id and set(exp.codes) <= codes:
                unused.remove(exp)
                tps.append(f)
                break
        else:
            fps.append(f)
    return tps, fps, unused


def match_findings(
    expected: list[ExpectedFinding], findings: list[Finding], case: Case
) -> tuple[Counter, Counter, Counter]:
    """(tp_by_rule, fp_by_rule, fn_by_rule)."""
    tps, fps, fns = pair_findings(expected, findings, case)
    return (
        Counter(f.rule_id for f in tps),
        Counter(f.rule_id for f in fps),
        Counter(e.rule_id for e in fns),
    )


class ExtractionScore(BaseModel):
    tp: int
    predicted: int
    expected: int


class CaseScore(BaseModel):
    case_id: str
    tp: dict[str, int] = Field(default_factory=dict)
    fp: dict[str, int] = Field(default_factory=dict)
    fn: dict[str, int] = Field(default_factory=dict)
    citations_total: int = 0
    citations_verified: int = 0
    extraction: ExtractionScore | None = None
    usage: Usage = Field(default_factory=Usage)
    seconds: float = 0.0
    error: str | None = None


def _triple(date_s, code, mods, charge_s):
    try:
        charge = parse_money(str(charge_s)) if charge_s is not None else None
    except ValueError:
        charge = None
    code = str(code).strip().upper() if code is not None else None
    mods = tuple(sorted(str(m).strip().upper() for m in (mods or []) if str(m).strip()))
    return (parse_date(date_s), code, mods, charge)


def _extraction(spec: CaseSpec, case: Case) -> ExtractionScore | None:
    if spec.bill_style == "summary":
        return None
    predicted = Counter(
        _triple(r.data.get("date_of_service"), r.data.get("code"), r.data.get("modifiers"),
                r.data.get("charge"))
        for r in case.records if r.type == "bill_line"
    )
    expected = Counter(
        _triple(ln.date.strftime("%m/%d/%Y"), ln.code, ln.modifiers, str(ln.charge))
        for ln in spec.lines
    )
    return ExtractionScore(
        tp=sum((predicted & expected).values()),
        predicted=sum(predicted.values()),
        expected=sum(expected.values()),
    )


def score_case(spec: CaseSpec, case: Case, seconds: float = 0.0) -> CaseScore:
    tp, fp, fn = match_findings(spec.expected_findings, case.findings, case)
    ids = [rid for f in case.findings for rid in f.evidence]
    verified = 0
    for rid in ids:
        try:
            verified += bool(case.record(rid).verified)
        except KeyError:  # dangling id: counted in the total, never as verified
            pass
    return CaseScore(
        case_id=spec.id, tp=dict(tp), fp=dict(fp), fn=dict(fn),
        citations_total=len(ids), citations_verified=verified,
        extraction=_extraction(spec, case), usage=case.usage, seconds=seconds,
    )


def error_score(spec: CaseSpec, exc: BaseException, seconds: float = 0.0) -> CaseScore:
    """A case that raised: every expected finding is a miss, and passed is False."""
    return CaseScore(
        case_id=spec.id, fn=dict(Counter(e.rule_id for e in spec.expected_findings)),
        seconds=seconds, error=f"{type(exc).__name__}: {exc}",
    )


class RuleStats(BaseModel):
    tp: int = 0
    fp: int = 0
    fn: int = 0

    @computed_field  # type: ignore[prop-decorator]
    @property
    def precision(self) -> float | None:
        return self.tp / (self.tp + self.fp) if self.tp + self.fp else None

    @computed_field  # type: ignore[prop-decorator]
    @property
    def recall(self) -> float | None:
        return self.tp / (self.tp + self.fn) if self.tp + self.fn else None



class ExtractionStats(BaseModel):
    tp: int = 0
    predicted: int = 0
    expected: int = 0

    @computed_field  # type: ignore[prop-decorator]
    @property
    def precision(self) -> float | None:
        return self.tp / self.predicted if self.predicted else None

    @computed_field  # type: ignore[prop-decorator]
    @property
    def recall(self) -> float | None:
        return self.tp / self.expected if self.expected else None



class Report(BaseModel):
    n_cases: int
    rules: dict[str, dict[str, RuleStats]]  # rule -> variant -> stats
    deterministic_rules: list[str]
    citation_rate: float | None
    clean_deterministic_fp: int
    extraction: dict[str, ExtractionStats]  # variant -> stats
    total_cost: Decimal
    mean_cost: Decimal
    total_seconds: float
    mean_seconds: float
    gates: dict[str, bool | None]  # None = n/a (does not block passed)
    gate_notes: dict[str, str] = Field(default_factory=dict)
    errors: dict[str, str] = Field(default_factory=dict)
    passed: bool


def _default_rules() -> set[str]:
    import investigator.modules  # noqa: F401  (registers the built-in modules)
    from investigator.modules.medical_bill.module import medical_bill

    return {c.id for c in medical_bill.checks() if c.kind == "deterministic"}


def aggregate(
    scores: list[tuple[CaseSpec, CaseScore]],
    rules: set[str] | None = None,
    filtered: bool = False,
) -> Report:
    """filtered=True (a --only run) makes the rule_coverage gate n/a."""
    det = set(rules) if rules is not None else _default_rules()
    stats: dict[str, dict[str, RuleStats]] = {}
    ext: dict[str, ExtractionStats] = {}
    cit_total = cit_ok = 0
    gated_cit_total = gated_cit_ok = 0
    clean_fp = 0
    total_cost, total_seconds = Decimal(0), 0.0
    errors: dict[str, str] = {}

    for spec, sc in scores:
        for field in ("tp", "fp", "fn"):
            for rule, n in getattr(sc, field).items():
                st = stats.setdefault(rule, {}).setdefault(spec.variant, RuleStats())
                setattr(st, field, getattr(st, field) + n)
        if sc.extraction is not None:
            e = ext.setdefault(spec.variant, ExtractionStats())
            e.tp += sc.extraction.tp
            e.predicted += sc.extraction.predicted
            e.expected += sc.extraction.expected
        cit_total += sc.citations_total
        cit_ok += sc.citations_verified
        total_cost += sc.usage.cost_usd
        total_seconds += sc.seconds
        if sc.error:
            errors[spec.id] = sc.error
        if spec.variant == GATED_VARIANT:
            gated_cit_total += sc.citations_total
            gated_cit_ok += sc.citations_verified
            if not spec.planted and not spec.expected_findings:
                clean_fp += sum(sc.tp.get(r, 0) + sc.fp.get(r, 0) for r in det)

    # Make sure every deterministic rule is reported, even with no instances.
    for rule in det:
        stats.setdefault(rule, {}).setdefault(GATED_VARIANT, RuleStats())
    gated = {r: stats[r].get(GATED_VARIANT, RuleStats()) for r in det}
    # Rules with nothing expected or predicted are n/a (None): neither pass nor fail.
    prec_ok = all(s.precision is None or s.precision >= PRECISION_MIN for s in gated.values())
    rec_ok = all(s.recall is None or s.recall >= RECALL_MIN for s in gated.values())
    gated_errors = {s.id: sc.error for s, sc in scores
                    if sc.error and s.variant == GATED_VARIANT}
    gates = {
        "citations": gated_cit_total == gated_cit_ok,
        "deterministic_precision": prec_ok,
        "deterministic_recall": rec_ok,
        "clean_zero_fp": clean_fp == 0,
        "no_errors": not gated_errors,
        "has_clean_cases": any(s.variant == GATED_VARIANT for s, _ in scores),
        "rule_coverage": (
            None if filtered else all(s.tp + s.fn > 0 for s in gated.values())
        ),
    }
    n = len(scores)
    notes = {r: "n/a" for r, s in gated.items() if s.precision is None and s.recall is None}
    return Report(
        n_cases=n, rules=stats, deterministic_rules=sorted(det),
        citation_rate=cit_ok / cit_total if cit_total else None,
        clean_deterministic_fp=clean_fp, extraction=ext,
        total_cost=total_cost, mean_cost=total_cost / n if n else Decimal(0),
        total_seconds=total_seconds, mean_seconds=total_seconds / n if n else 0.0,
        gates=gates, gate_notes=notes, errors=errors, passed=all(v is not False for v in gates.values()),
    )
