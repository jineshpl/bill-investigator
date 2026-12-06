"""Build tiny synthetic PDFs and PNGs at test time (no binaries committed)."""
from __future__ import annotations

from pathlib import Path

from PIL import Image, ImageDraw, ImageFont
from reportlab.lib.utils import ImageReader
from reportlab.pdfgen import canvas

_FONT_CANDIDATES = [
    "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
    "/usr/share/fonts/truetype/liberation/LiberationSans-Regular.ttf",
]


def _font(size: int) -> ImageFont.ImageFont:
    for p in _FONT_CANDIDATES:
        if Path(p).exists():
            return ImageFont.truetype(p, size)
    return ImageFont.load_default(size)


def text_image(lines: list[str], size: tuple[int, int] = (1200, 400)) -> Image.Image:
    img = Image.new("RGB", size, "white")
    draw = ImageDraw.Draw(img)
    font = _font(48)
    y = 60
    for line in lines:
        draw.text((60, y), line, fill="black", font=font)
        y += 80
    return img


def make_text_pdf(path: Path, pages: list[str]) -> Path:
    c = canvas.Canvas(str(path))
    for text in pages:
        c.setFont("Helvetica", 14)
        c.drawString(72, 700, text)
        c.showPage()
    c.save()
    return path


def make_image_only_pdf(path: Path, lines: list[str]) -> Path:
    c = canvas.Canvas(str(path), pagesize=(612, 300))
    c.drawImage(ImageReader(text_image(lines)), 0, 0, width=612, height=204)
    c.showPage()
    c.save()
    return path


def make_text_png(path: Path, lines: list[str], rotate: float = 0.0) -> Path:
    img = text_image(lines)
    if rotate:
        img = img.rotate(rotate, expand=True, fillcolor="white")
    img.save(path)
    return path


def make_encrypted_pdf(path: Path, text: str = "SECRET BILL") -> Path:
    c = canvas.Canvas(str(path), encrypt="pw")
    c.drawString(72, 700, text)
    c.showPage()
    c.save()
    return path


def make_empty_pdf(path: Path) -> Path:
    path.write_bytes(b"%PDF-1.4\n% not really a pdf\ngarbage\n")
    return path


def make_zero_page_pdf(path: Path) -> Path:
    """A structurally valid PDF whose page tree is empty."""
    objs = [
        b"<</Type/Catalog/Pages 2 0 R>>",
        b"<</Type/Pages/Kids[]/Count 0>>",
    ]
    out = b"%PDF-1.4\n"
    offsets = []
    for i, body in enumerate(objs, 1):
        offsets.append(len(out))
        out += b"%d 0 obj\n%s\nendobj\n" % (i, body)
    xref = len(out)
    out += b"xref\n0 %d\n0000000000 65535 f \n" % (len(objs) + 1)
    for off in offsets:
        out += b"%010d 00000 n \n" % off
    out += b"trailer\n<</Root 1 0 R/Size %d>>\nstartxref\n%d\n%%%%EOF\n" % (len(objs) + 1, xref)
    path.write_bytes(out)
    return path


def make_lines_pdf(path: Path, pages: list[list[str]]) -> Path:
    """One text line per entry, several lines per page."""
    c = canvas.Canvas(str(path))
    for lines in pages:
        c.setFont("Helvetica", 12)
        y = 720
        for line in lines:
            c.drawString(72, y, line)
            y -= 20
        c.showPage()
    c.save()
    return path
