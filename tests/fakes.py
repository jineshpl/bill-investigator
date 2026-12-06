from __future__ import annotations

from investigator.core.backend import ModelResult
from investigator.core.models import Usage


class ClassifyBackend:
    """Fake backend whose extract() answers with a fixed Classification kind."""

    name = "fake"

    def __init__(self, kind: str):
        self.kind = kind
        self.calls: list[tuple[str, str]] = []

    def extract(self, doc, schema, instructions, effort):
        self.calls.append((instructions, effort))
        return ModelResult(
            schema(kind=self.kind, reason="fake"), Usage(input_tokens=3, output_tokens=1)
        )

    def generate(self, instructions, inputs, effort):
        raise NotImplementedError
