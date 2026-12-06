from __future__ import annotations

from pathlib import Path
from typing import Literal, Protocol

from pydantic import BaseModel

from investigator.core.backend import ModelBackend
from investigator.core.models import Case, Document, Finding, Record


class Check(Protocol):
    id: str
    kind: Literal["deterministic", "model"]

    def run(self, case: Case, backend: ModelBackend | None) -> list[Finding]: ...


class DisputeModule(Protocol):
    id: str
    document_kinds: list[str]

    def extraction_schemas(self) -> dict[str, type[BaseModel]]:
        """Extraction schema keyed by document kind."""
        ...

    def extraction_instructions(self, kind: str) -> str:
        """Model instructions for extracting a document of this kind."""
        ...

    def records_from_extraction(self, doc: Document, extraction: BaseModel) -> list[Record]: ...

    def money_fields(self) -> dict[str, list[str]]:
        """Money field names keyed by record type."""
        ...

    def line_record_types(self) -> list[str]:
        """Record types whose `code`, `date_of_service` and `units` the verifier checks."""
        ...

    def checks(self) -> list[Check]: ...

    def eval_cases_dir(self) -> Path: ...
