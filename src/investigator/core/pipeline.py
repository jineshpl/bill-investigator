from __future__ import annotations

from pathlib import Path
from uuid import uuid4

from investigator.core.backend import ModelBackend, UsageMeter
from investigator.core.classify import classify
from investigator.core.extract import extract_document
from investigator.core.ingest import ingest
from investigator.core.models import Case
from investigator.core.registry import UNRECOGNIZED, all_kinds, module_for_kinds
from investigator.core.verify import verify_all


def run_case(
    paths: list[Path], backend: ModelBackend, work_dir: Path, case_id: str | None = None
) -> Case:
    """ingest -> classify -> pick module -> extract -> verify -> checks -> usage.

    IngestError propagates. Documents the module does not handle keep their kind
    (possibly "unrecognized") and produce no records.
    """
    case_id = case_id or uuid4().hex[:8]
    meter = UsageMeter(backend)
    case_dir = Path(work_dir) / case_id
    documents = [ingest(Path(p), f"d{i}", case_dir) for i, p in enumerate(paths, 1)]

    known = all_kinds()
    for doc in documents:
        doc.kind, _ = classify(doc, meter, known)

    module = module_for_kinds({d.kind or UNRECOGNIZED for d in documents})
    if module is None:
        return Case(id=case_id, module_id=None, documents=documents, usage=meter.total)

    records = []
    for doc in documents:
        if doc.kind in module.document_kinds:
            doc_records, _ = extract_document(doc, module, meter)
            records.extend(doc_records)
    records = verify_all(
        records,
        {d.id: d for d in documents},
        module.money_fields(),
        line_types=module.line_record_types(),
    )

    case = Case(id=case_id, module_id=module.id, documents=documents, records=records)
    for check in module.checks():
        case.findings.extend(check.run(case, meter if check.kind == "model" else None))
    case.usage = meter.total
    return case
