from decimal import Decimal

from investigator.__main__ import main
from investigator.core.backend import CacheMiss, ModelResult
from investigator.core.classify import Classification
from investigator.core.models import Usage
from tests.core.test_pipeline import FakeBackend, LINE, bill_extraction, bill_line
from tests.fixtures.make_fixtures import make_lines_pdf


def test_cli_prints_table_and_cost(tmp_path, capsys):
    bill = make_lines_pdf(tmp_path / "bill.pdf", [["Acme Clinic Statement", LINE, LINE]])
    backend = FakeBackend(bill_extraction(bill_line(LINE), bill_line(LINE)))
    code = main(["run", str(bill), "--work-dir", str(tmp_path / "w")], backend=backend)
    out = capsys.readouterr().out
    assert code == 0
    assert "duplicate_charge" in out and "$10.00" in out and "high" in out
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
