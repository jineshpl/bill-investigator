"""Oracle: the Case a PERFECT extraction of a CaseSpec would produce.

Values are the printed strings the renderers draw (same helpers, same
formatting), run through the module's own records_from_extraction with every
record marked verified. Running the deterministic checks on this Case shows
what each rule should find, so corpus labels can be proven before any model
call.
"""
from __future__ import annotations

from pathlib import Path

from investigator.core.models import Case, Document, Page
from investigator.eval._layout import LINES_PER_PAGE, fmt_date, money
from investigator.eval.render_bill import _row as _bill_row
from investigator.eval.render_eob import _row as _eob_row, eob_totals
from investigator.eval.spec import CaseSpec
from investigator.modules.medical_bill.module import medical_bill
from investigator.modules.medical_bill.schemas import (
    BillExtraction, BillHeader, BillLineItem, EobExtraction, EobHeader, EobLineItem,
)


def _code_type(code: str) -> str:
    return "CPT" if code.isdigit() else "HCPCS"


def _bill_extraction(spec: CaseSpec) -> BillExtraction:
    p = spec.provider
    itemized = spec.bill_style != "summary"
    with_bal = spec.bill_style == "itemized_with_line_balances"
    last = max(1, -(-len(spec.lines) // LINES_PER_PAGE)) if itemized else 1
    header = BillHeader(
        page=last,
        source_text=(
            f"TOTAL CHARGES {money(spec.printed_total_charges)} "
            f"ADJUSTMENTS {money(spec.printed_adjustments)} "
            f"PAYMENTS {money(spec.printed_payments)} "
            f"BALANCE DUE {money(spec.printed_balance_due)}"
        ),
        provider=p.name,
        account_number=p.account_number,
        statement_date=fmt_date(p.statement_date),
        total_charges=money(spec.printed_total_charges),
        adjustments=money(spec.printed_adjustments),
        payments=money(spec.printed_payments),
        balance_due=money(spec.printed_balance_due),
    )
    items: list[BillLineItem] = []
    if itemized:
        for i, ln in enumerate(spec.lines):
            row = _bill_row(ln, spec, with_bal)
            items.append(BillLineItem(
                page=i // LINES_PER_PAGE + 1,
                source_text=" ".join(row),
                date_of_service=row[0],
                code=ln.code,
                modifiers=list(ln.modifiers),
                code_type=_code_type(ln.code),
                description=ln.description,
                units=ln.units,
                charge=row[4],
                adjustment=row[5] if with_bal else None,
                payment=row[6] if with_bal else None,
                line_balance=row[7] if with_bal else None,
            ))
    return BillExtraction(header=header, is_itemized=itemized, line_items=items)


def _eob_extraction(spec: CaseSpec) -> EobExtraction:
    eob = spec.eob
    assert eob is not None
    lines = spec.eob_lines
    billed, paid, owed = eob_totals(spec)
    header = EobHeader(
        page=max(1, -(-len(lines) // LINES_PER_PAGE)),
        source_text=(
            f"TOTAL BILLED {billed} TOTAL PLAN PAID {paid} "
            f"TOTAL PATIENT RESPONSIBILITY {owed}"
        ),
        payer=eob.payer,
        claim_number=eob.claim_number,
        processed_date=fmt_date(eob.processed_date),
        total_billed=billed,
        total_plan_paid=paid,
        total_patient_responsibility=owed,
    )
    items = []
    for i, ln in enumerate(lines):
        row = _eob_row(ln)
        items.append(EobLineItem(
            page=i // LINES_PER_PAGE + 1,
            source_text=" ".join(row),
            date_of_service=row[0],
            code=ln.code,
            modifiers=list(ln.modifiers),
            billed=row[2],
            allowed=row[3],
            plan_paid=row[4],
            deductible=row[5],
            copay=row[6],
            coinsurance=row[7],
            not_covered=row[8],
            patient_responsibility=row[9],
            remark_codes=list(ln.remark_codes),
        ))
    return EobExtraction(header=header, line_items=items)


def _doc(id_: str, kind: str) -> Document:
    return Document(id=id_, path=Path(f"{id_}.pdf"), media_type="application/pdf",
                    pages=[], kind=kind)


def _print_pages(doc: Document, records: list) -> None:
    """Give doc pages that print each of its records' rows, as the rendered PDF does."""
    rows: dict[int, list[str]] = {}
    for r in records:
        if r.doc_id == doc.id:
            rows.setdefault(r.source.page, []).append(r.source.source_text)
    doc.pages = [
        Page(doc_id=doc.id, number=n, image_path=Path(f"{doc.id}-{n}.png"),
             text="\n".join(rows[n]), text_source="pdf")
        for n in sorted(rows)
    ]


def oracle_case(spec: CaseSpec) -> Case:
    bill_kind = "summary_bill" if spec.bill_style == "summary" else "itemized_bill"
    bill_doc = _doc("bill", bill_kind)
    docs, records = [bill_doc], medical_bill.records_from_extraction(
        bill_doc, _bill_extraction(spec)
    )
    if spec.eob is not None:
        eob_doc = _doc("eob", "eob")
        docs.append(eob_doc)
        records += medical_bill.records_from_extraction(eob_doc, _eob_extraction(spec))
    for doc in docs:
        _print_pages(doc, records)
    for r in records:
        r.verified = True
    return Case(id=spec.id, module_id=medical_bill.id, documents=docs, records=records)
