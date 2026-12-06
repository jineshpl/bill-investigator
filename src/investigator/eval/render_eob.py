"""Render an Explanation of Benefits PDF from a CaseSpec."""
from __future__ import annotations

from reportlab.pdfgen.canvas import Canvas

from investigator.eval._layout import (
    BOLD, FONT, MARGIN, PAGE_H, chunk, draw_table, draw_totals, fmt_date,
    footer, money, render_pdf,
)
from investigator.eval.spec import ZERO, CaseSpec, LineSpec

_HEADERS = ["Date", "Code", "Billed", "Allowed", "Plan Paid", "Deduct", "Copay",
            "Coins", "Not Cov", "You Owe", "Remark"]
_WIDTHS = [48, 56, 44, 44, 44, 44, 44, 44, 44, 44, 76]  # sized for $99,999.99 at 7pt


def _row(ln: LineSpec) -> list[str]:
    def m(v):
        return money(ZERO if v is None else v)
    return [fmt_date(ln.date), ln.code_with_modifiers, money(ln.charge),
            money(ln.eob_allowed), money(ln.eob_plan_paid), m(ln.deductible),
            m(ln.copay), m(ln.coinsurance), m(ln.not_covered),
            money(ln.eob_patient_responsibility), " ".join(ln.remark_codes)]


def eob_totals(spec: CaseSpec) -> tuple[str, str, str]:
    """Printed (total billed, total plan paid, total patient responsibility)."""
    lines = spec.eob_lines
    return (
        money(sum((ln.charge for ln in lines), ZERO)),
        money(sum((ln.eob_plan_paid for ln in lines), ZERO)),
        money(sum((ln.eob_patient_responsibility for ln in lines), ZERO)),
    )


def render_eob(spec: CaseSpec) -> bytes:
    eob = spec.eob
    assert eob is not None
    lines = spec.eob_lines
    pages = chunk(lines)

    def draw(c: Canvas, i: int, n: int) -> None:
        y = PAGE_H - 50
        c.setFont(BOLD, 14)
        c.drawString(MARGIN, y, eob.payer)
        c.setFont(BOLD, 12)
        c.drawRightString(612 - MARGIN, y, "EXPLANATION OF BENEFITS")
        c.setFont(FONT, 9)
        c.drawString(MARGIN, y - 14, "This is not a bill.")
        c.drawRightString(612 - MARGIN, y - 14, f"Claim Number: {eob.claim_number}")
        c.drawRightString(612 - MARGIN, y - 26, f"Processed Date: {fmt_date(eob.processed_date)}")
        c.drawString(MARGIN, y - 44, f"Provider: {spec.provider.name}")
        y -= 70
        y = draw_table(c, y, _HEADERS, [_row(ln) for ln in pages[i]], _WIDTHS,
                       set(range(2, 10)), size=7) - 10
        if i == n - 1:
            billed, paid, owed = eob_totals(spec)
            draw_totals(c, y - 10, [
                ("TOTAL BILLED", billed),
                ("TOTAL PLAN PAID", paid),
                ("TOTAL PATIENT RESPONSIBILITY", owed),
            ])
        else:
            c.setFont(FONT, 8)
            c.drawString(MARGIN, y, "Continued on next page")
        footer(c, i, n)

    return render_pdf(draw, len(pages))
