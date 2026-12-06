from __future__ import annotations

from collections import defaultdict
from pathlib import Path

from investigator.core.backend import ModelBackend
from investigator.core.models import Case, Document, Finding, Page, Record
from investigator.modules.medical_bill import prompts
from investigator.modules.medical_bill.checks._common import verified_records
from investigator.modules.medical_bill.matching import parse_date
from investigator.modules.medical_bill.schemas import UpcodingJudgement

_EM_CODES = {str(c) for c in range(99202, 99216)}


def _code(r: Record) -> str:
    return str(r.data.get("code") or "").strip().upper()


def _day(r: Record):
    raw = r.data.get("date_of_service")
    return parse_date(raw) or (str(raw).strip() if raw else None)


def _is_em(r: Record) -> bool:
    return _code(r) in _EM_CODES


def build_judgement_doc(bill_lines: list[Record]) -> Document:
    """Render verified bill lines as a text/plain document for the model.

    Lists each E/M line, then the other lines printed for the same dates.
    """
    em = [r for r in bill_lines if _is_em(r)]
    days = {_day(r) for r in em}
    context = defaultdict(list)
    for r in bill_lines:
        if not _is_em(r) and _day(r) in days:
            context[r.data.get("date_of_service")].append(r)
    out = ["Visit (E/M) lines:"]
    for r in em:
        d = r.data
        out.append(
            f"- {d.get('date_of_service')} | {_code(r)} | {d.get('description')} | "
            f"units {d.get('units')} | charge {d.get('charge')}"
        )
    if context:
        out.append("")
        out.append("Other services printed for the same dates:")
        for date, rows in context.items():
            for r in rows:
                out.append(f"- {date} | {_code(r) or '-'} | {r.data.get('description')}")
    text = "\n".join(out)
    page = Page(
        doc_id="upcoding", number=1, image_path=Path("upcoding.txt"), text=text, text_source="pdf"
    )
    return Document(
        id="upcoding", path=Path("upcoding.txt"), media_type="text/plain", pages=[page]
    )


class PossibleUpcoding:
    id = "possible_upcoding"
    kind = "model"

    def run(self, case: Case, backend: ModelBackend | None) -> list[Finding]:
        lines = verified_records(case, "bill_line")
        em = [r for r in lines if _is_em(r)]
        if not em or backend is None:
            return []
        doc = build_judgement_doc(lines)
        result = backend.extract(doc, UpcodingJudgement, prompts.UPCODING, "high")
        if not result.value.concern:
            return []
        return [
            Finding(
                rule_id=self.id,
                severity="low",
                title="Worth asking about: the level of the office visit billed",
                explanation=(
                    f"{result.value.reason.strip()} This is a question to put to the "
                    "provider, not a conclusion: it may be worth asking how the visit "
                    "level was chosen."
                ),
                dollar_impact=None,
                evidence=[r.id for r in em],
                confidence="model_judged",
            )
        ]
