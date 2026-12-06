"""Eval runner: generate documents, run the pipeline, score, gate."""
from __future__ import annotations

import argparse
import json
import sys
import time
from pathlib import Path

import investigator.modules  # noqa: F401  (registers the built-in modules)
from investigator.core.backend import ModelBackend
from investigator.core.cache import backend_from_env
from investigator.core.pipeline import run_case
from investigator.eval.generate import generate_case
from investigator.eval.metrics import (
    CaseScore, Report, aggregate, error_score, score_case,
)
from investigator.eval.spec import CaseSpec, load_case


def run_eval(
    specs: list[CaseSpec], backend: ModelBackend, out_dir: Path, filtered: bool = False
) -> Report:
    base = Path(out_dir) / "eval"
    scores: list[tuple[CaseSpec, CaseScore]] = []
    for spec in specs:
        start = time.perf_counter()
        try:
            paths = generate_case(spec, base / "docs")
            case = run_case(paths, backend, base / "work", case_id=spec.id)
            score = score_case(spec, case, time.perf_counter() - start)
        except Exception as e:  # one bad case must not stop the run
            score = error_score(spec, e, time.perf_counter() - start)
        scores.append((spec, score))
    return aggregate(scores, filtered=filtered)


def _pct(v: float | None) -> str:
    return "n/a" if v is None else f"{v:.2f}"


def format_report(rep: Report) -> str:
    lines = [f"{'rule':<26}{'variant':<11}{'tp':>4}{'fp':>4}{'fn':>4}{'P':>7}{'R':>7}"]
    for rule in sorted(rep.rules):
        mark = "" if rule in rep.deterministic_rules else " (model-judged)"
        for variant, s in sorted(rep.rules[rule].items()) or [("-", None)]:
            if s is None:
                continue
            lines.append(
                f"{rule:<26}{variant:<11}{s.tp:>4}{s.fp:>4}{s.fn:>4}"
                f"{_pct(s.precision):>7}{_pct(s.recall):>7}{mark}"
            )
    lines.append("")
    for variant, e in sorted(rep.extraction.items()):
        lines.append(f"extraction [{variant}]: precision {_pct(e.precision)} "
                     f"recall {_pct(e.recall)} ({e.tp}/{e.predicted} pred, {e.expected} exp)")
    lines.append(f"citation verification rate: {_pct(rep.citation_rate)}")
    lines.append("gates (clean_pdf):")
    for g, ok in rep.gates.items():
        lines.append(f"  {g:<26}{'n/a' if ok is None else 'PASS' if ok else 'FAIL'}")
    if rep.gate_notes:
        lines.append("  n/a rules: " + ", ".join(sorted(rep.gate_notes)))
    for cid, err in rep.errors.items():
        lines.append(f"  ERROR {cid}: {err}")
    lines.append(f"cases {rep.n_cases}  total cost ${rep.total_cost:.4f}  "
                 f"mean cost ${rep.mean_cost:.4f}  mean {rep.mean_seconds:.1f}s")
    lines.append("RESULT: " + ("PASS" if rep.passed else "FAIL"))
    return "\n".join(lines)


def main(argv: list[str] | None = None, backend: ModelBackend | None = None) -> int:
    p = argparse.ArgumentParser(prog="python -m investigator.eval")
    p.add_argument("--cases", type=Path, default=Path("eval_cases/medical_bill"))
    p.add_argument("--cache-mode", choices=["live", "record", "replay"], default=None)
    p.add_argument("--cache-dir", type=Path, default=Path("tests/cassettes"))
    p.add_argument("--only", nargs="+", metavar="ID", default=None)
    p.add_argument("--out", type=Path, default=Path("out"))
    args = p.parse_args(argv)

    specs = [load_case(f) for f in sorted(args.cases.glob("*.yaml"))]
    if args.only:
        unknown = set(args.only) - {s.id for s in specs}
        if unknown:
            print(f"error: unknown case ids: {sorted(unknown)}", file=sys.stderr)
            return 2
        specs = [s for s in specs if s.id in set(args.only)]
    backend = backend or backend_from_env(args.cache_mode, args.cache_dir)
    rep = run_eval(specs, backend, args.out, filtered=bool(args.only))
    report_path = args.out / "eval" / "report.json"
    report_path.parent.mkdir(parents=True, exist_ok=True)
    report_path.write_text(json.dumps(rep.model_dump(mode="json"), indent=2))
    print(format_report(rep))
    return 0 if rep.passed else 1
