"""Shared formatting and table drawing helpers for the renderers."""
from __future__ import annotations

from datetime import date
from decimal import Decimal
from io import BytesIO
from typing import Callable

from reportlab.lib.pagesizes import letter
from reportlab.pdfbase.pdfmetrics import stringWidth
from reportlab.pdfgen.canvas import Canvas

LINES_PER_PAGE = 25
PAGE_W, PAGE_H = letter
MARGIN = 40
ROW_H = 16
FONT, BOLD, SIZE = "Helvetica", "Helvetica-Bold", 8


def money(d: Decimal) -> str:
    sign = "-" if d < 0 else ""
    return f"{sign}${abs(d):,.2f}"


def fmt_date(d: date) -> str:
    return d.strftime("%m/%d/%Y")


def chunk(items: list, n: int = LINES_PER_PAGE) -> list[list]:
    return [items[i:i + n] for i in range(0, len(items), n)] or [[]]


def fit(text: str, width: float, font: str = FONT, size: float = SIZE,
        clip: bool = False, column: str = "") -> str:
    """Fit text in width. Only free text (clip=True) is shortened, with an
    ellipsis; any other cell that does not fit raises rather than misprint."""
    if stringWidth(text, font, size) <= width:
        return text
    if not clip:
        raise ValueError(f"value {text!r} does not fit in column {column!r}")
    while text and stringWidth(text + "...", font, size) > width:
        text = text[:-1]
    return text + "..."


def draw_table(c: Canvas, y: float, headers: list[str], rows: list[list[str]],
               widths: list[float], right_cols: set[int], size: float = SIZE,
               clip_cols: frozenset[int] = frozenset()) -> float:
    """Draw a header + rows table starting at y (top); return y below it."""
    x0 = MARGIN
    c.setFont(BOLD, size)
    c.setFillGray(0.9)
    c.rect(x0 - 2, y - 4, sum(widths) + 4, ROW_H, stroke=0, fill=1)
    c.setFillGray(0)
    for table_row, font in [(headers, BOLD)] + [(r, FONT) for r in rows]:
        x = x0
        c.setFont(font, size)
        for i, (cell, w) in enumerate(zip(table_row, widths)):
            cell = fit(cell, w - 4, font, size, i in clip_cols, headers[i])
            if i in right_cols:
                c.drawRightString(x + w - 4, y, cell)
            else:
                c.drawString(x, y, cell)
            x += w
        y -= ROW_H
    c.line(x0 - 2, y + ROW_H - 4, x0 + sum(widths) + 2, y + ROW_H - 4)
    return y


def draw_totals(c: Canvas, y: float, items: list[tuple[str, str]]) -> float:
    x_label, x_val = PAGE_W - MARGIN - 220, PAGE_W - MARGIN
    for label, value in items:
        c.setFont(BOLD, 9)
        c.drawString(x_label, y, label)
        c.drawRightString(x_val, y, value)
        y -= 14
    return y


def render_pdf(draw_page: Callable[[Canvas, int, int], None], n_pages: int) -> bytes:
    buf = BytesIO()
    c = Canvas(buf, pagesize=letter, invariant=1)  # invariant: reproducible bytes
    for i in range(n_pages):
        draw_page(c, i, n_pages)
        c.showPage()
    c.save()
    return buf.getvalue()


def footer(c: Canvas, page: int, total: int) -> None:
    c.setFont(FONT, 7)
    c.drawCentredString(PAGE_W / 2, 24, f"Page {page + 1} of {total}")
