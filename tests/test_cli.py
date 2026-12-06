import pytest

from investigator.__main__ import main
from investigator.core.backend import CacheMiss, ModelRefusal, TruncatedOutput
from investigator.core.classify import Classification
from tests.core.test_pipeline import PHANTOM, FakeBackend, LINE, bill_extraction, bill_line
from tests.fixtures.make_fixtures import make_lines_pdf


def test_cli_prints_table_and_cost(tmp_path, capsys):
    bill = make_lines_pdf(tmp_path / "bill.pdf", [["Acme Clinic Statement", LINE, LINE]])
    backend = FakeBackend(bill_extraction(bill_line(LINE), bill_line(LINE)))
    code = main(["run", str(bill), "--work-dir", str(tmp_path / "w")], backend=backend)
    out = capsys.readouterr().out
    assert code == 0
    assert "Charge for 36415 appears 2 times" in out and "$10.00" in out and "high" in out
    assert "duplicate_charge" not in out  # users see titles, not rule ids
    assert "It may be worth asking the provider" in out  # the explanation is printed
    assert "couldn't be confirmed" not in out
    assert "Total cost: $1.0" in out


def test_cli_ingest_error_exits_2(tmp_path, capsys):
    code = main(["run", str(tmp_path / "nope.pdf"), "--work-dir", str(tmp_path / "w")], backend=FakeBackend(None))
    assert code == 2
    err = capsys.readouterr().err
    assert err.startswith("error:") and len(err.strip().splitlines()) == 1


def test_cli_cache_miss_exits_2(tmp_path, capsys):
    class Missing:
        name = "m"

        def extract(self, *a):
            raise CacheMiss("no recorded response for x.json")

    bill = make_lines_pdf(tmp_path / "bill.pdf", [["Acme Clinic Statement"]])
    code = main(["run", str(bill), "--work-dir", str(tmp_path / "w")], backend=Missing())
    assert code == 2
    assert "no recorded response" in capsys.readouterr().err


def test_cache_miss_message_suggests_live(tmp_path):
    from investigator.core.cache import CachingBackend
    from investigator.core.models import Document

    doc = Document(id="d", path=tmp_path / "nope.pdf", media_type="application/pdf", pages=[])
    (tmp_path / "nope.pdf").write_bytes(b"x")
    with pytest.raises(CacheMiss, match="--cache-mode live"):
        CachingBackend(FakeBackend(None), tmp_path / "c", "replay").extract(
            doc, Classification, "i", "low"
        )


class Raising:
    name = "r"

    def __init__(self, exc):
        self.exc = exc

    def extract(self, *a):
        raise self.exc

    generate = extract


def _api_error():
    import anthropic
    import httpx2

    req = httpx2.Request("POST", "https://api.anthropic.com/v1/messages")
    return anthropic.APIConnectionError(message="Connection error.\nretry later", request=req)


@pytest.mark.parametrize("exc, needle", [
    (ModelRefusal("model refused extraction of d1"), "refused"),
    (TruncatedOutput("output hit max_tokens for d1"), "max_tokens"),
    (_api_error(), "Connection error"),
])
def test_cli_model_errors_exit_2_one_line(tmp_path, capsys, exc, needle):
    bill = make_lines_pdf(tmp_path / "bill.pdf", [["Acme Clinic Statement"]])
    code = main(["run", str(bill), "--work-dir", str(tmp_path / "w")], backend=Raising(exc))
    assert code == 2
    captured = capsys.readouterr()
    assert needle in captured.err
    assert captured.err.startswith("error:") and len(captured.err.strip().splitlines()) == 1
    assert captured.out == ""


def test_cli_bad_cache_mode_exits_2(tmp_path, capsys, monkeypatch):
    monkeypatch.setenv("INVESTIGATOR_CACHE_MODE", "replya")
    bill = make_lines_pdf(tmp_path / "bill.pdf", [["Acme Clinic Statement"]])
    assert main(["run", str(bill), "--work-dir", str(tmp_path / "w")]) == 2
    err = capsys.readouterr().err
    assert err.startswith("error:") and "INVESTIGATOR_CACHE_MODE" in err
    assert len(err.strip().splitlines()) == 1


def test_cli_reports_unconfirmed_records_and_no_bare_no_findings(tmp_path, capsys):
    bill = make_lines_pdf(tmp_path / "bill.pdf", [["Acme Clinic Statement", LINE]])
    backend = FakeBackend(bill_extraction(bill_line(LINE), bill_line(PHANTOM, code="99999", charge="$5.00")))
    code = main(["run", str(bill), "--work-dir", str(tmp_path / "w")], backend=backend)
    out = capsys.readouterr().out
    assert code == 0
    assert "1 of 3 records couldn't be confirmed against the document" in out
    assert "No findings." not in out
    assert "no problems found among the 2 confirmed records" in out.lower()


def test_cli_clean_bill_says_no_findings(tmp_path, capsys):
    bill = make_lines_pdf(tmp_path / "bill.pdf", [["Acme Clinic Statement", LINE]])
    code = main(["run", str(bill), "--work-dir", str(tmp_path / "w")],
                backend=FakeBackend(bill_extraction(bill_line(LINE))))
    out = capsys.readouterr().out
    assert code == 0 and "No findings." in out and "confirmed" not in out


def _capture_backend_args(monkeypatch, module):
    seen = {}

    def fake(mode=None, cache_dir=None):
        seen.update(mode=mode, cache_dir=cache_dir)
        raise CacheMiss("stop here")

    monkeypatch.setattr(module, "backend_from_env", fake)
    return seen


def test_cli_cache_dir_defaults_to_user_cache_and_flag_overrides(tmp_path, monkeypatch):
    import investigator.__main__ as cli

    seen = _capture_backend_args(monkeypatch, cli)
    bill = make_lines_pdf(tmp_path / "bill.pdf", [["Acme Clinic Statement"]])
    assert main(["run", str(bill), "--work-dir", str(tmp_path / "w")]) == 2
    assert seen["cache_dir"] is None  # backend_from_env picks env or the user cache dir
    assert main(["run", str(bill), "--cache-dir", str(tmp_path / "c")]) == 2
    assert seen["cache_dir"] == tmp_path / "c"


def test_eval_uses_repo_cassettes(tmp_path, monkeypatch):
    from pathlib import Path

    import investigator.eval.run as ev

    seen = _capture_backend_args(monkeypatch, ev)
    try:
        ev.main(["--only", "clean-01-itemized-office", "--out", str(tmp_path)])
    except CacheMiss:
        pass
    assert seen["cache_dir"] == Path("tests/cassettes")
