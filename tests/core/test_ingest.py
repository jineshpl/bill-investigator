import pytest

from investigator.core.ingest import IngestError, ingest
from tests.fixtures import make_fixtures as mf


def test_text_pdf_uses_pdf_layer(tmp_path):
    p = mf.make_text_pdf(
        tmp_path / "bill.pdf",
        ["Hospital statement page one with charges", "Summary: TOTAL CHARGES $500.00"],
    )
    doc = ingest(p, "d1", tmp_path / "work")
    assert doc.media_type == "application/pdf"
    assert len(doc.pages) == 2
    assert doc.pages[1].text_source == "pdf"
    assert "$500.00" in doc.pages[1].text
    assert all(pg.image_path.exists() for pg in doc.pages)
    assert doc.pages[1].image_path == tmp_path / "work" / "d1" / "page-2.png"


def test_image_only_pdf_falls_back_to_ocr(tmp_path):
    p = mf.make_image_only_pdf(tmp_path / "scan.pdf", ["TOTAL CHARGES $500.00"])
    doc = ingest(p, "d2", tmp_path / "work")
    assert doc.pages[0].text_source == "ocr"
    assert "500.00" in doc.pages[0].text


def test_rotated_photo_ocr(tmp_path):
    p = mf.make_text_png(tmp_path / "photo.png", ["TOTAL CHARGES $500.00"], rotate=4)
    doc = ingest(p, "d3", tmp_path / "work")
    assert doc.media_type == "image/png"
    assert len(doc.pages) == 1
    assert doc.pages[0].text_source == "ocr"
    assert "500.00" in doc.pages[0].text


def test_jpeg_media_type(tmp_path):
    p = tmp_path / "photo.jpg"
    mf.text_image(["TOTAL CHARGES $500.00"]).save(p)
    doc = ingest(p, "d4", tmp_path / "work")
    assert doc.media_type == "image/jpeg"
    assert doc.pages[0].image_path.suffix == ".png"


def test_zero_page_pdf_raises(tmp_path):
    with pytest.raises(IngestError, match="no pages"):
        ingest(mf.make_zero_page_pdf(tmp_path / "z.pdf"), "d5", tmp_path / "work")


def test_corrupt_pdf_raises(tmp_path):
    with pytest.raises(IngestError, match="not a readable PDF"):
        ingest(mf.make_empty_pdf(tmp_path / "e.pdf"), "d5b", tmp_path / "work")


def test_encrypted_pdf_raises(tmp_path):
    with pytest.raises(IngestError, match="(?i)encrypted|password"):
        ingest(mf.make_encrypted_pdf(tmp_path / "x.pdf"), "d6", tmp_path / "work")


def test_unsupported_extension_raises(tmp_path):
    p = tmp_path / "bill.docx"
    p.write_bytes(b"x")
    with pytest.raises(IngestError, match="(?i)unsupported"):
        ingest(p, "d7", tmp_path / "work")


def test_exif_rotated_photo_is_transposed(tmp_path):
    from PIL import Image

    upright = mf.text_image(["TOTAL CHARGES $500.00"])
    stored = upright.rotate(90, expand=True)  # camera stored it sideways...
    exif = Image.Exif()
    exif[0x0112] = 6  # ...and tagged it "rotate 90 CW to display"
    p = tmp_path / "phone.jpg"
    stored.save(p, exif=exif)
    doc = ingest(p, "d5", tmp_path / "work")
    with Image.open(doc.pages[0].image_path) as page:
        assert page.size == upright.size
    assert "500.00" in doc.pages[0].text
