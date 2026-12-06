from __future__ import annotations

from decimal import Decimal
from pathlib import Path
from typing import Any, Literal

from pydantic import BaseModel, Field


class Usage(BaseModel):
    input_tokens: int = 0
    output_tokens: int = 0
    cost_usd: Decimal = Decimal(0)

    def __add__(self, other: Usage) -> Usage:
        return Usage(
            input_tokens=self.input_tokens + other.input_tokens,
            output_tokens=self.output_tokens + other.output_tokens,
            cost_usd=self.cost_usd + other.cost_usd,
        )


class Page(BaseModel):
    doc_id: str
    number: int  # 1-based
    image_path: Path
    text: str
    text_source: Literal["pdf", "ocr"]


class Document(BaseModel):
    id: str
    path: Path
    media_type: Literal["application/pdf", "image/png", "image/jpeg", "text/plain"]
    pages: list[Page]
    kind: str | None = None

    def joined_text(self) -> str:
        """All page text, as sent to the model and as hashed for cache keys."""
        return "\n\n".join(page.text for page in self.pages)


class SourceRef(BaseModel):
    doc_id: str
    page: int
    source_text: str


class Record(BaseModel):
    id: str
    doc_id: str
    type: str  # for example "bill_line"
    data: dict[str, Any]
    source: SourceRef
    verified: bool = False
    verify_note: str | None = None


class Finding(BaseModel):
    rule_id: str
    severity: Literal["high", "medium", "low"]
    title: str
    explanation: str
    dollar_impact: Decimal | None
    evidence: list[str] = Field(min_length=1)  # record ids
    confidence: Literal["deterministic", "model_judged"]


class Case(BaseModel):
    id: str
    module_id: str | None
    documents: list[Document]
    records: list[Record] = Field(default_factory=list)
    findings: list[Finding] = Field(default_factory=list)
    usage: Usage = Field(default_factory=Usage)

    def record(self, id: str) -> Record:
        for r in self.records:
            if r.id == id:
                return r
        raise KeyError(id)
