from pathlib import Path

import pytest

from investigator.core.models import Document, Page, Record, SourceRef
from investigator.core.verify import normalize, verify_all, verify_record


def make_doc(*texts: str, doc_id: str = "d1") -> Document:
    pages = [
        Page(doc_id=doc_id, number=i, image_path=Path(f"p{i}.png"), text=t, text_source="pdf")
        for i, t in enumerate(texts, start=1)
    ]
    return Document(id=doc_id, path=Path("x.pdf"), media_type="application/pdf", pages=pages)


def make_rec(snippet: str, page: int = 1, data: dict | None = None, type: str = "bill_line") -> Record:
    return Record(
        id="r1", doc_id="d1", type=type, data=data or {},
        source=SourceRef(doc_id="d1", page=page, source_text=snippet),
    )


LINE = "99213 OFFICE VISIT 1 $180.00"


def test_exact_snippet_verifies():
    doc = make_doc("Header\n" + LINE + "\nTotal $180.00")
    rec = make_rec(LINE, data={"charge": "$180.00"})
    out = verify_record(rec, doc, ["charge"])
    assert out.verified is True
    assert rec.verified is False  # input not mutated


def test_ocr_noise_still_verifies():
    doc = make_doc("99213 0FFICE VISIT 1 $180.00")
    assert verify_record(make_rec(LINE), doc, []).verified is True


def test_invented_snippet_fails():
    doc = make_doc("Something else entirely about lab work")
    out = verify_record(make_rec(LINE), doc, [])
    assert out.verified is False
    assert "not found" in out.verify_note


def test_wrong_page_fails():
    doc = make_doc("Nothing relevant here at all", "Page two has " + LINE)
    out = verify_record(make_rec(LINE, page=1), doc, [])
    assert out.verified is False
    assert "not found" in out.verify_note


def test_missing_page():
    doc = make_doc(LINE)
    out = verify_record(make_rec(LINE, page=5), doc, [])
    assert out.verified is False
    assert out.verify_note == "page 5 not found"


def test_amount_mismatch_fails():
    doc = make_doc(LINE)
    out = verify_record(make_rec(LINE, data={"charge": "$810.00"}), doc, ["charge"])
    assert out.verified is False
    assert "charge" in out.verify_note


def test_amount_format_differs_but_verifies():
    snippet = "99214 OFFICE VISIT 1 1,234.00"
    doc = make_doc(snippet)
    out = verify_record(make_rec(snippet, data={"charge": "$1234"}), doc, ["charge"])
    assert out.verified is True


def test_credit_printed_without_sign_verifies():
    snippet = "Payment received 50.00"
    doc = make_doc(snippet)
    out = verify_record(make_rec(snippet, data={"amount": "-$50.00"}), doc, ["amount"])
    assert out.verified is True


def test_null_money_field_skipped_and_unparseable_fails():
    doc = make_doc(LINE)
    assert verify_record(make_rec(LINE, data={"charge": None}), doc, ["charge"]).verified
    out = verify_record(make_rec(LINE, data={"charge": "abc"}), doc, ["charge"])
    assert out.verified is False
    assert "charge" in out.verify_note


def test_normalize():
    assert normalize("A–B  “x”\n y") == 'a-b "x" y'


def test_verify_all():
    doc = make_doc(LINE)
    good, bad = make_rec(LINE), make_rec("totally invented text xyz 999")
    out = verify_all([good, bad], {"d1": doc}, {})
    assert [r.verified for r in out] == [True, False]
    with pytest.raises(KeyError):
        verify_all([good], {}, {})


def test_snippet_longer_than_page_fails():
    doc = make_doc("$180.00")
    out = verify_record(make_rec("99213 office visit 1 $180.00 plus invented extra stuff"), doc, [])
    assert out.verified is False
    assert "not found" in out.verify_note


@pytest.mark.parametrize("page_text", ["", "some text"])
def test_empty_snippet_fails(page_text):
    out = verify_record(make_rec("   "), make_doc(page_text), [])
    assert out.verified is False
    assert out.verify_note == "empty source_text"
