from __future__ import annotations

from pathlib import Path

from pydantic import BaseModel

from investigator.core.models import Document, Record, SourceRef
from investigator.core.module import Check
from investigator.modules.medical_bill import prompts
from investigator.modules.medical_bill.checks import (
    BilledNotOnEob,
    BillEobAmountMismatch,
    DuplicateCharge,
    PaymentNotCredited,
    PossibleUpcoding,
    SummaryBillOnly,
    TotalsDontAddUp,
    UnitsOutlier,
)
from investigator.modules.medical_bill.schemas import BillExtraction, EobExtraction


class MedicalBillModule:
    id = "medical_bill"
    document_kinds = ["itemized_bill", "summary_bill", "eob"]

    def extraction_schemas(self) -> dict[str, type[BaseModel]]:
        return {
            "itemized_bill": BillExtraction,
            "summary_bill": BillExtraction,
            "eob": EobExtraction,
        }

    def extraction_instructions(self, kind: str) -> str:
        if kind in ("itemized_bill", "summary_bill"):
            return prompts.BILL
        if kind == "eob":
            return prompts.EOB
        raise ValueError(f"unknown document kind: {kind!r}")

    def records_from_extraction(self, doc: Document, extraction: BaseModel) -> list[Record]:
        if isinstance(extraction, BillExtraction):
            header_type, line_type = "bill_header", "bill_line"
        elif isinstance(extraction, EobExtraction):
            header_type, line_type = "eob_header", "eob_line"
        else:
            raise ValueError(f"unsupported extraction: {type(extraction).__name__}")
        header = self._record(doc, header_type, 0, extraction.header)
        if isinstance(extraction, BillExtraction):
            header.data["is_itemized"] = extraction.is_itemized
        records = [header]
        records += [
            self._record(doc, line_type, i, item) for i, item in enumerate(extraction.line_items)
        ]
        return records

    @staticmethod
    def _record(doc: Document, type_: str, index: int, item) -> Record:
        return Record(
            id=f"{doc.id}:{type_}:{index}",
            doc_id=doc.id,
            type=type_,
            data=item.model_dump(exclude={"page", "source_text"}),
            source=SourceRef(doc_id=doc.id, page=item.page, source_text=item.source_text),
        )

    def money_fields(self) -> dict[str, list[str]]:
        return {
            "bill_header": ["total_charges", "adjustments", "payments", "balance_due"],
            "bill_line": ["charge", "adjustment", "payment", "line_balance"],
            "eob_header": ["total_billed", "total_plan_paid", "total_patient_responsibility"],
            "eob_line": ["billed", "plan_paid", "patient_responsibility"],
        }

    def line_record_types(self) -> list[str]:
        return ["bill_line", "eob_line"]

    def checks(self) -> list[Check]:
        return [
            DuplicateCharge(),
            TotalsDontAddUp(),
            UnitsOutlier(),
            SummaryBillOnly(),
            BillEobAmountMismatch(),
            BilledNotOnEob(),
            PaymentNotCredited(),
            PossibleUpcoding(),
        ]

    def eval_cases_dir(self) -> Path:
        return Path(__file__).resolve().parents[4] / "eval_cases" / "medical_bill"


medical_bill = MedicalBillModule()
