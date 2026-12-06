"""A fake ModelBackend that answers exactly what a perfect model would.

Documents are located by generate_case's layout (<...>/<case_id>/{bill,eob}.<ext>).
"""
from __future__ import annotations

from decimal import Decimal

from investigator.core.classify import Classification
from investigator.core.models import Document, Usage
from investigator.core.backend import ModelResult
from investigator.eval.oracle import _bill_extraction, _eob_extraction
from investigator.eval.spec import CaseSpec
from investigator.modules.medical_bill.schemas import (
    BillExtraction, EobExtraction, UpcodingJudgement,
)


class OracleBackend:
    name = "oracle"

    def __init__(self, specs: list[CaseSpec]):
        self.specs = {s.id: s for s in specs}
        self.calls = 0

    def _locate(self, doc: Document) -> tuple[CaseSpec, str]:
        for part in doc.path.parts:
            if part in self.specs:
                return self.specs[part], doc.path.stem.split("_")[-1]
        raise KeyError(f"no spec for {doc.path}")

    def extract(self, doc, schema, instructions, effort):
        self.calls += 1
        usage = Usage(input_tokens=10, output_tokens=5, cost_usd=Decimal("0.01"))
        if schema is UpcodingJudgement:  # model-judged rule: no concern
            return ModelResult(UpcodingJudgement(concern=False, reason=""), usage)
        spec, which = self._locate(doc)
        if schema is Classification:
            kind = "eob" if which == "eob" else (
                "summary_bill" if spec.bill_style == "summary" else "itemized_bill")
            return ModelResult(Classification(kind=kind, reason="oracle"), usage)
        if schema is BillExtraction:
            return ModelResult(_bill_extraction(spec), usage)
        if schema is EobExtraction:
            return ModelResult(_eob_extraction(spec), usage)
        raise AssertionError(schema)

    def generate(self, instructions, inputs, effort):
        raise AssertionError("oracle backend does not generate text")
