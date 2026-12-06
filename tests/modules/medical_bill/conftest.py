from __future__ import annotations

from pathlib import Path

import pytest

from investigator.core.models import Case, Document, Page, Record, SourceRef

_BILL_LINE = {
    "date_of_service": "12/05/2026",
    "code": "99213",
    "modifiers": [],
    "code_type": "CPT",
    "description": "Office visit",
    "units": 1,
    "charge": "$100.00",
    "adjustment": None,
    "payment": None,
    "line_balance": None,
}
_BILL_HEADER = {
    "provider": "Acme Clinic",
    "account_number": "A-1",
    "statement_date": "12/20/2026",
    "total_charges": None,
    "adjustments": None,
    "payments": None,
    "balance_due": None,
}
_EOB_LINE = {
    "date_of_service": "12/05/2026",
    "code": "99213",
    "modifiers": [],
    "billed": "$100.00",
    "allowed": None,
    "plan_paid": None,
    "deductible": None,
    "copay": None,
    "coinsurance": None,
    "not_covered": None,
    "patient_responsibility": None,
    "remark_codes": [],
}
_EOB_HEADER = {
    "payer": "Plan",
    "claim_number": "C-1",
    "processed_date": "12/25/2026",
    "total_billed": None,
    "total_plan_paid": None,
    "total_patient_responsibility": None,
}


def _doc(id_: str, kind: str, records: list[Record]) -> Document:
    """A document whose pages print exactly the records' source_text, one row each."""
    rows: dict[int, list[str]] = {}
    for r in records:
        if r.doc_id == id_:
            rows.setdefault(r.source.page, []).append(r.source.source_text)
    pages = [
        Page(doc_id=id_, number=n, image_path=Path(f"{id_}-{n}.png"), text="\n".join(rows[n]),
             text_source="pdf")
        for n in sorted(rows)
    ]
    return Document(id=id_, path=Path(f"{id_}.pdf"), media_type="application/pdf", pages=pages,
                    kind=kind)


def _printed_row(type_: str, index: int, data: dict) -> str:
    if type_ not in ("bill_line", "eob_line"):
        return f"{type_} {index}"
    code = " ".join(str(data.get("code") or "").split())
    if data.get("modifiers"):
        code += "-" + "-".join(data["modifiers"])
    amount = data.get("charge") if type_ == "bill_line" else data.get("billed")
    return f"{data.get('date_of_service')} {code} {data.get('description', '')} " \
           f"{data.get('units', '')} {amount}"


def _record(doc_id: str, type_: str, index: int, defaults: dict, overrides: dict) -> Record:
    data = {**defaults, **overrides}
    page = data.pop("page", 1)
    verified = data.pop("verified", True)
    source_text = data.pop("source_text", None) or _printed_row(type_, index, data)
    return Record(
        id=f"{doc_id}:{type_}:{index}",
        doc_id=doc_id,
        type=type_,
        data=data,
        source=SourceRef(doc_id=doc_id, page=page, source_text=source_text),
        verified=verified,
    )


def build_case(
    bill_lines=(),
    bill_header=None,
    eob_lines=(),
    eob_header=None,
    *,
    is_itemized: bool = True,
) -> Case:
    """Build a Case of verified records. Each line or header is a dict of overrides.

    Per-record special keys: ``page`` (default 1), ``verified`` (default True),
    ``source_text`` (default: the printed row built from the data). ``bill_header``
    is only created when given; the header gets ``is_itemized`` unless the override
    sets it. Each document's pages print every record's source_text, one row each.
    """
    kinds, records = [], []
    if bill_lines or bill_header is not None:
        kinds.append(("bill", "itemized_bill" if is_itemized else "summary_bill"))
        if bill_header is not None:
            h = {"is_itemized": is_itemized, **bill_header}
            records.append(_record("bill", "bill_header", 0, _BILL_HEADER, h))
        for i, line in enumerate(bill_lines):
            records.append(_record("bill", "bill_line", i, _BILL_LINE, line))
    if eob_lines or eob_header is not None:
        kinds.append(("eob", "eob"))
        if eob_header is not None:
            records.append(_record("eob", "eob_header", 0, _EOB_HEADER, eob_header))
        for i, line in enumerate(eob_lines):
            records.append(_record("eob", "eob_line", i, _EOB_LINE, line))
    documents = [_doc(id_, kind, records) for id_, kind in kinds]
    return Case(id="c1", module_id="medical_bill", documents=documents, records=records)


@pytest.fixture
def make_case():
    return build_case
