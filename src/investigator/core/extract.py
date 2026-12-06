from __future__ import annotations

from investigator.core.backend import ModelBackend
from investigator.core.models import Document, Record, Usage
from investigator.core.module import DisputeModule


def extract_document(
    doc: Document, module: DisputeModule, backend: ModelBackend
) -> tuple[list[Record], Usage]:
    schemas = module.extraction_schemas()
    if doc.kind is None or doc.kind not in schemas:
        raise ValueError(f"document {doc.id!r} has no extractable kind: {doc.kind!r}")
    result = backend.extract(
        doc, schemas[doc.kind], module.extraction_instructions(doc.kind), "medium"
    )
    return module.records_from_extraction(doc, result.value), result.usage
