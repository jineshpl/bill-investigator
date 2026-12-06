from datetime import date
from decimal import Decimal
from pathlib import Path
import re

import pytest
import yaml

from investigator.core.ingest import ingest
from investigator.eval.generate import generate_case, main
from investigator.eval.spec import CaseSpec, LineSpec, load_case


def _line(i: int, **kw) -> dict:
    base = dict(
        date=date(2025, 3, 1), code=f"{70000 + i}", modifiers=[],
        description=f"Imaging study {i}", units=1, charge=Decimal("100.00") + i,
    )
    base.update(kw)
    return base


def _spec(n: int, **kw) -> CaseSpec:
    data = dict(
        id=f"case-{n}", variant="clean_pdf", bill_style="itemized",
        provider={"name": "Example Medical Group", "address": "1 Fake St, Springfield, ZZ 00000",
                  "account_number": "ACCT-1001", "statement_date": date(2025, 4, 1)},
        payer="Sample Health Plan",
        lines=[_line(i) for i in range(n)],
    )
    data.update(kw)
    return CaseSpec(**data)


def _text(path: Path, tmp_path: Path):
    return ingest(path, "d", tmp_path / "work")


def test_generated_bill_text_has_lines(tmp_path):
    spec = _spec(3, lines=[_line(0, modifiers=["RT"], charge=Decimal("1234.00")), _line(1), _line(2)])
    paths = generate_case(spec, tmp_path / "out")
    assert paths == [tmp_path / "out" / "case-3" / "bill.pdf"]
    doc = _text(paths[0], tmp_path)
    text = doc.joined_text()
    for code in ("70000-RT", "70001", "70002"):
        assert code in text
    assert "$1,234.00" in text and "03/01/2025" in text
    assert "TOTAL CHARGES" in text and "$1,437.00" in text


def test_pagination(tmp_path):
    spec = _spec(40)
    (bill,) = generate_case(spec, tmp_path / "out")
    doc = _text(bill, tmp_path)
    assert len(doc.pages) == 2
    assert "TOTAL CHARGES" not in doc.pages[0].text
    assert "TOTAL CHARGES" in doc.pages[1].text


def test_photo_variant_deterministic(tmp_path):
    spec = _spec(3, variant="photo")
    a = generate_case(spec, tmp_path / "a")
    b = generate_case(spec, tmp_path / "b")
    assert [p.name for p in a] == ["bill.png"]
    assert a[0].read_bytes() == b[0].read_bytes()


def test_photo_variant_rejects_multipage(tmp_path):
    with pytest.raises(ValueError, match="single-page"):
        generate_case(_spec(40, variant="photo"), tmp_path / "out")


def test_summary_style_has_no_line_items(tmp_path):
    spec = _spec(3, bill_style="summary")
    (bill,) = generate_case(spec, tmp_path / "out")
    text = _text(bill, tmp_path).joined_text()
    for i in range(3):
        assert f"{70000 + i}" not in text
    assert "TOTAL CHARGES" in text


def test_clean_case_defaults_consistent(tmp_path):
    lines = [
        _line(0, charge=Decimal("200.00"), allowed=Decimal("150.00"),
              patient_responsibility=Decimal("30.00")),
        _line(1, charge=Decimal("80.00"), omit_from_eob=True),
    ]
    spec = _spec(2, lines=lines, bill_style="itemized_with_line_balances",
                 eob={"payer": "Sample Health Plan", "claim_number": "CLM-77",
                      "processed_date": date(2025, 3, 20)})
    bill, eob = generate_case(spec, tmp_path / "out")
    assert eob.name == "eob.pdf"
    bt = _text(bill, tmp_path).joined_text()
    # total 280, adjustments 50, payments 120, balance 110
    for label, val in (("TOTAL CHARGES", "$280.00"), ("ADJUSTMENTS", "$50.00"),
                       ("PAYMENTS", "$120.00"), ("BALANCE DUE", "$110.00")):
        assert re.search(rf"{label}\s+{re.escape(val)}", bt)
    et = _text(eob, tmp_path).joined_text()
    assert "CLM-77" in et and "70000" in et and "70001" not in et
    assert "$150.00" in et and "$30.00" in et


def test_overrides_and_offset(tmp_path):
    spec = _spec(1, totals_offset=Decimal("25.00"), balance_due=Decimal("7.00"))
    (bill,) = generate_case(spec, tmp_path / "out")
    t = _text(bill, tmp_path).joined_text()
    assert "$125.00" in t and "$7.00" in t  # charge 100 + 25 offset


def test_inconsistent_eob_line_rejected():
    with pytest.raises(ValueError, match="70000"):
        _spec(1, lines=[_line(0, allowed=Decimal("50"), plan_paid=Decimal("10"),
                              patient_responsibility=Decimal("10"))],
              eob={"payer": "P", "claim_number": "C", "processed_date": date(2025, 3, 2)})
    ok = _spec(1, lines=[_line(0, allowed=Decimal("50"), plan_paid=Decimal("10"),
                               patient_responsibility=Decimal("10"), allow_inconsistent=True)],
               eob={"payer": "P", "claim_number": "C", "processed_date": date(2025, 3, 2)})
    assert ok.lines[0].allow_inconsistent


def test_yaml_load_and_cli(tmp_path, capsys):
    cases = tmp_path / "cases"
    cases.mkdir()
    (cases / "a.yaml").write_text(yaml.safe_dump({
        "id": "yaml-case", "variant": "clean_pdf", "bill_style": "itemized",
        "provider": {"name": "Example Clinic", "address": "2 Fake Rd", "account_number": "A1",
                     "statement_date": date(2025, 4, 1)},
        "payer": "Sample Health Plan",
        "lines": [{"date": date(2025, 3, 1), "code": "99213", "modifiers": [],
                   "description": "Office visit", "units": 1, "charge": 125.5}],
        "planted": [],
    }))
    spec = load_case(cases / "a.yaml")
    assert spec.lines[0].charge == Decimal("125.5")
    assert main([str(cases), str(tmp_path / "out")]) == 0
    assert "1" in capsys.readouterr().out
    assert (tmp_path / "out" / "yaml-case" / "bill.pdf").exists()


def _eob(**kw):
    d = {"payer": "Sample Health Plan", "claim_number": "CLM-9", "processed_date": date(2025, 3, 20)}
    d.update(kw)
    return d


def _partial_lines(n: int = 3):
    lines = [
        _line(0, charge=Decimal("12345.00"), allowed=Decimal("10000.00"),
              patient_responsibility=Decimal("2500.00"), copay=Decimal("40.00"),
              remark_codes=["CO-45", "PR-1"]),
        _line(1, charge=Decimal("300.00"), allowed=Decimal("200.00"),
              patient_responsibility=Decimal("50.00")),
    ]
    lines += [_line(i + 2, charge=Decimal("80.00"), allowed=Decimal("60.00"),
                    patient_responsibility=Decimal("10.00")) for i in range(n - 2)]
    return lines


def test_balance_equals_eob_patient_responsibility():
    spec = _spec(3, lines=_partial_lines() + [_line(9, charge=Decimal("75.00"), omit_from_eob=True)],
                 eob=_eob(), bill_style="itemized_with_line_balances")
    pr = sum((ln.eob_patient_responsibility for ln in spec.eob_lines), Decimal(0))
    # unlisted line's full charge is owed on the bill but not on the EOB
    assert spec.printed_balance_due == pr + Decimal("75.00")
    clean = _spec(3, lines=_partial_lines(), eob=_eob())
    pr = sum((ln.eob_patient_responsibility for ln in clean.lines), Decimal(0))
    assert clean.printed_balance_due == pr


def test_line_balances_sum_to_balance_due(tmp_path):
    spec = _spec(3, lines=_partial_lines() + [_line(9, charge=Decimal("75.00"), omit_from_eob=True)],
                 eob=_eob(), bill_style="itemized_with_line_balances")
    text = _text(generate_case(spec, tmp_path / "o")[0], tmp_path).joined_text()
    import re
    bals = []
    for ln in spec.lines:
        row = next(r for r in text.splitlines() if ln.code_with_modifiers in r)
        bals.append(Decimal(re.findall(r"\$([\d,]+\.\d\d)", row)[-1].replace(",", "")))
    assert sum(bals) == spec.printed_balance_due
    m = re.search(r"BALANCE DUE\s+\$([\d,\.]+)", text)
    assert Decimal(m.group(1).replace(",", "")) == spec.printed_balance_due


def test_multipage_eob_totals_and_labeled_header(tmp_path):
    lines = [_line(i, charge=Decimal("100.00"), allowed=Decimal("80.00"),
                   patient_responsibility=Decimal("20.00")) for i in range(40)]
    spec = _spec(40, lines=lines, eob=_eob())
    bill, eob = generate_case(spec, tmp_path / "o")
    import re
    doc = _text(eob, tmp_path)
    assert len(doc.pages) == 2
    assert "TOTAL BILLED" not in doc.pages[0].text
    last = doc.pages[1].text
    assert re.search(r"TOTAL BILLED\s+\$4,000\.00", last)
    assert re.search(r"TOTAL PLAN PAID\s+\$2,400\.00", last)
    assert re.search(r"TOTAL PATIENT RESPONSIBILITY\s+\$800\.00", last)
    bt = _text(bill, tmp_path).pages[-1].text
    assert re.search(r"TOTAL CHARGES\s+\$4,000\.00", bt)
    assert re.search(r"ADJUSTMENTS\s+\$800\.00", bt)
    assert re.search(r"PAYMENTS\s+\$2,400\.00", bt)
    assert re.search(r"BALANCE DUE\s+\$800\.00", bt)


def test_wide_values_render_intact(tmp_path):
    spec = _spec(3, lines=_partial_lines(), eob=_eob())
    _, eob = generate_case(spec, tmp_path / "o")
    text = _text(eob, tmp_path).joined_text()
    assert "CO-45 PR-1" in text and "$12,345.00" in text and "$10,000.00" in text


def test_unfittable_cell_raises_and_writes_nothing(tmp_path):
    spec = _spec(1, lines=[_line(0, charge=Decimal("1234567890.00"), allowed=Decimal("1234567890.00"))],
                 eob=_eob())
    with pytest.raises(ValueError, match="does not fit"):
        generate_case(spec, tmp_path / "o")
    assert not (tmp_path / "o").exists()
