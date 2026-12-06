import json
from pathlib import Path

import pytest

from investigator.eval.run import run_eval, main
from investigator.eval.spec import load_case
from tests.eval.oracle_backend import OracleBackend

CORPUS = Path(__file__).resolve().parents[2] / "eval_cases" / "medical_bill"


# clean multipage, a denied-line multi-error case, a summary-bill case, a mismatch case
IDS = [
    "clean-05-multipage-pt40",
    "multi-03-denied-units-paynotcred",
    "one-summary-01",
    "one-mismatch-01-adjustment",
]


def _pick():
    return IDS


def test_end_to_end_with_oracle_backend(tmp_path):
    ids = _pick()
    specs = [load_case(CORPUS / f"{i}.yaml") for i in ids]
    rep = run_eval(specs, OracleBackend(specs), tmp_path, filtered=True)
    assert rep.errors == {}
    assert rep.passed, rep.model_dump(mode="json")
    assert rep.n_cases == len(ids)
    assert any(r["clean_pdf"].tp for r in rep.rules.values() if "clean_pdf" in r)
    assert (tmp_path / "eval" / "docs" / ids[0]).is_dir()
    assert rep.extraction["clean_pdf"].recall == 1.0
    assert rep.extraction["clean_pdf"].precision == 1.0


def test_cache_miss_is_recorded_not_raised(tmp_path):
    specs = [load_case(CORPUS / f"{i}.yaml") for i in _pick()[:1]]

    class Broken(OracleBackend):
        def extract(self, *a, **k):
            from investigator.core.backend import CacheMiss
            raise CacheMiss("nope")

    rep = run_eval(specs, Broken(specs), tmp_path)
    assert rep.passed is False
    assert "CacheMiss" in rep.errors[specs[0].id]


def test_main_writes_report_and_exit_code(tmp_path, monkeypatch, capsys):
    ids = _pick()
    specs = [load_case(CORPUS / f"{i}.yaml") for i in ids]
    code = main(
        ["--cases", str(CORPUS), "--only", *ids, "--out", str(tmp_path)],
        backend=OracleBackend(specs),
    )
    assert code == 0
    data = json.loads((tmp_path / "eval" / "report.json").read_text())
    assert data["passed"] is True
    assert isinstance(data["total_cost"], str)
    assert data["gates"]["rule_coverage"] is None  # --only run
    dup = data["rules"]["units_outlier"]["clean_pdf"]
    assert dup["precision"] == 1.0 and dup["recall"] == 1.0
    assert data["rules"]["duplicate_charge"]["clean_pdf"]["precision"] is None
    ext = data["extraction"]["clean_pdf"]
    assert ext["precision"] == 1.0 and ext["recall"] == 1.0
    out = capsys.readouterr().out
    assert "duplicate_charge" in out and "PASS" in out


def test_main_exit_1_on_failure(tmp_path):
    specs = [load_case(CORPUS / f"{_pick()[0]}.yaml")]

    class Broken(OracleBackend):
        def extract(self, *a, **k):
            raise RuntimeError("x")

    assert main(["--cases", str(CORPUS), "--only", specs[0].id, "--out", str(tmp_path)],
                backend=Broken(specs)) == 1


def test_main_photo_only_run_fails(tmp_path, capsys):
    photo = "photo-clean-01-itemized-office"
    assert main(["--cases", str(CORPUS), "--only", photo, "--out", str(tmp_path)],
                backend=OracleBackend([])) == 1
    assert "has_clean_cases" in capsys.readouterr().out
