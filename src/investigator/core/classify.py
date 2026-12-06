from __future__ import annotations

from pydantic import BaseModel

from investigator.core.backend import ModelBackend
from investigator.core.models import Document, Usage
from investigator.core.registry import UNRECOGNIZED


class Classification(BaseModel):
    kind: str
    reason: str


def classify(
    doc: Document, backend: ModelBackend, known_kinds: list[str]
) -> tuple[str, Usage]:
    """Return one of known_kinds, or "unrecognized"; usage is for cost totals."""
    instructions = (
        "Classify this document. Answer with exactly one of these kinds: "
        + ", ".join(known_kinds)
        + f'. If it matches none of them, answer "{UNRECOGNIZED}". '
        "Give a one-sentence reason."
    )
    result = backend.extract(doc, Classification, instructions, "low")
    by_lower = {k.lower(): k for k in known_kinds}
    kind = by_lower.get(result.value.kind.strip().lower(), UNRECOGNIZED)
    return kind, result.usage
