"""Render a provider bill PDF from a CaseSpec."""
from __future__ import annotations

from reportlab.pdfgen.canvas import Canvas

from investigator.eval._layout import (
    BOLD, FONT, MARGIN, PAGE_H, chunk, draw_table, draw_totals, fmt_date,
    footer, money, render_pdf,
)
from investigator.eval.spec import ZERO, CaseSpec, LineSpec

_BASE = (["Date", "Code", "Description", "Units", "Charge"], [58, 70, 230, 40, 60], {3, 4})
_BAL = (
    ["Date", "Code", "Description", "Units", "Charge", "Adj", "Paid", "Balance"],
    [56, 66, 150, 32, 56, 52, 52, 56], {3, 4, 5, 6, 7},
)


def _row(ln: LineSpec, spec: CaseSpec, with_balances: bool) -> list[str]:
    row = [fmt_date(ln.date), ln.code_with_modifiers, ln.description, str(ln.units),
           money(ln.charge)]
    if with_balances:
        if ln.omit_from_eob or spec.eob is None:
            adj, paid, bal = ZERO, ZERO, ln.charge
        else:
            adj = ln.charge - ln.eob_allowed
            paid, bal = ln.eob_plan_paid, ln.eob_patient_responsibility
        row += [money(adj), money(paid), money(bal)]
    return row


def _header(c: Canvas, spec: CaseSpec) -> float:
    p = spec.provider
    y = PAGE_H - 50
    c.setFont(BOLD, 14)
    c.drawString(MARGIN, y, p.name)
    c.setFont(FONT, 9)
    c.drawString(MARGIN, y - 14, p.address)
    c.setFont(BOLD, 12)
    c.drawRightString(612 - MARGIN, y, "STATEMENT")
    c.setFont(FONT, 9)
    c.drawRightString(612 - MARGIN, y - 14, f"Account Number: {p.account_number}")
    c.drawRightString(612 - MARGIN, y - 26, f"Statement Date: {fmt_date(p.statement_date)}")
    c.drawString(MARGIN, y - 44, f"Insurance on file: {spec.payer}")
    return y - 70


def render_bill(spec: CaseSpec) -> bytes:
    summary = spec.bill_style == "summary"
    with_bal = spec.bill_style == "itemized_with_line_balances"
    headers, widths, right = _BAL if with_bal else _BASE
    pages = [[]] if summary else chunk(spec.lines)

    def draw(c: Canvas, i: int, n: int) -> None:
        y = _header(c, spec)
        if summary:
            dates = sorted(ln.date for ln in spec.lines)
            c.setFont(FONT, 9)
            c.drawString(MARGIN, y, "Summary of charges for services rendered "
                         f"{fmt_date(dates[0])} - {fmt_date(dates[-1])}" if dates
                         else "Summary of charges")
            y -= 30
        else:
            rows = [_row(ln, spec, with_bal) for ln in pages[i]]
            y = draw_table(c, y, headers, rows, widths, right, clip_cols=frozenset({2})) - 10
        if i == n - 1:
            draw_totals(c, y - 10, [
                ("TOTAL CHARGES", money(spec.printed_total_charges)),
                ("ADJUSTMENTS", money(spec.printed_adjustments)),
                ("PAYMENTS", money(spec.printed_payments)),
                ("BALANCE DUE", money(spec.printed_balance_due)),
            ])
        else:
            c.setFont(FONT, 8)
            c.drawString(MARGIN, y, "Continued on next page")
        footer(c, i, n)

    return render_pdf(draw, len(pages))
