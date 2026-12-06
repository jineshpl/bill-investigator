from __future__ import annotations

from pathlib import Path

import cv2
import numpy as np
import pdfplumber
import pypdfium2 as pdfium
import pytesseract
from PIL import Image, ImageOps

from investigator.core.models import Document, Page

RENDER_DPI = 200
MIN_TEXT_CHARS = 20

_IMAGE_TYPES = {".png": "image/png", ".jpg": "image/jpeg", ".jpeg": "image/jpeg"}


class IngestError(Exception):
    """Raised when a file cannot be ingested; the message is human-readable."""


def preprocess_for_ocr(img: Image.Image) -> Image.Image:
    """Grayscale, deskew (minAreaRect on thresholded ink), then Otsu threshold."""
    gray = np.array(img.convert("L"))
    _, ink = cv2.threshold(gray, 0, 255, cv2.THRESH_BINARY_INV + cv2.THRESH_OTSU)
    coords = cv2.findNonZero(ink)
    if coords is not None and len(coords) > 10:
        angle = cv2.minAreaRect(coords)[-1]
        # Normalize to a small skew in (-45, 45].
        if angle > 45:
            angle -= 90
        elif angle < -45:
            angle += 90
        if abs(angle) > 0.1:
            h, w = gray.shape
            m = cv2.getRotationMatrix2D((w / 2, h / 2), angle, 1.0)
            gray = cv2.warpAffine(
                gray, m, (w, h), flags=cv2.INTER_CUBIC,
                borderMode=cv2.BORDER_CONSTANT, borderValue=255,
            )
    _, bw = cv2.threshold(gray, 0, 255, cv2.THRESH_BINARY + cv2.THRESH_OTSU)
    return Image.fromarray(bw)


def ocr(img: Image.Image) -> str:
    return pytesseract.image_to_string(preprocess_for_ocr(img), config="--psm 6")


def ingest(path: Path, doc_id: str, work_dir: Path) -> Document:
    path = Path(path)
    suffix = path.suffix.lower()
    if not path.is_file():
        raise IngestError(f"File not found: {path.name}")
    out_dir = Path(work_dir) / doc_id
    out_dir.mkdir(parents=True, exist_ok=True)
    if suffix == ".pdf":
        return _ingest_pdf(path, doc_id, out_dir)
    if suffix in _IMAGE_TYPES:
        return _ingest_image(path, doc_id, out_dir, _IMAGE_TYPES[suffix])
    raise IngestError(
        f"Unsupported file type '{suffix or path.name}'. Use a PDF, PNG or JPEG."
    )


def _ingest_image(path: Path, doc_id: str, out_dir: Path, media_type: str) -> Document:
    try:
        with Image.open(path) as im:
            # Phone photos are often stored sideways with an EXIF orientation tag.
            img = ImageOps.exif_transpose(im).convert("RGB")
    except Exception as e:  # PIL raises several types
        raise IngestError(f"Could not read image {path.name}: {e}") from e
    image_path = out_dir / "page-1.png"
    img.save(image_path)
    page = Page(
        doc_id=doc_id, number=1, image_path=image_path, text=ocr(img), text_source="ocr"
    )
    return Document(id=doc_id, path=path, media_type=media_type, pages=[page])


def _ingest_pdf(path: Path, doc_id: str, out_dir: Path) -> Document:
    try:
        pdf = pdfium.PdfDocument(str(path))
    except pdfium.PdfiumError as e:
        msg = str(e)
        if "password" in msg.lower():
            raise IngestError(
                f"{path.name} is encrypted or password-protected; remove the password and try again."
            ) from e
        # pdfium refuses to open a PDF with an empty page tree; pdfplumber can
        # tell that apart from a corrupt file.
        try:
            with pdfplumber.open(path) as probe:
                if len(probe.pages) == 0:
                    raise IngestError(f"{path.name} is a PDF with no pages.") from e
        except IngestError:
            raise
        except Exception:
            pass
        raise IngestError(f"{path.name} is not a readable PDF: {msg}") from e
    try:
        n = len(pdf)
        if n == 0:
            raise IngestError(f"{path.name} is a PDF with no pages.")
        try:
            plumber = pdfplumber.open(path)
        except Exception as e:
            raise IngestError(f"{path.name} is not a readable PDF: {e}") from e
        pages: list[Page] = []
        with plumber:
            for i in range(n):
                try:
                    img = pdf[i].render(scale=RENDER_DPI / 72).to_pil().convert("RGB")
                    text = plumber.pages[i].extract_text() or ""
                except Exception as e:
                    raise IngestError(f"Could not read page {i + 1} of {path.name}: {e}") from e
                image_path = out_dir / f"page-{i + 1}.png"
                img.save(image_path)
                if len("".join(text.split())) >= MIN_TEXT_CHARS:
                    source = "pdf"
                else:
                    text, source = ocr(img), "ocr"
                pages.append(
                    Page(doc_id=doc_id, number=i + 1, image_path=image_path,
                         text=text, text_source=source)
                )
    finally:
        pdf.close()
    return Document(id=doc_id, path=path, media_type="application/pdf", pages=pages)
