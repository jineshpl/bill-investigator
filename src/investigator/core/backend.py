from __future__ import annotations

from dataclasses import dataclass
from typing import Generic, Literal, Protocol, TypeVar

from pydantic import BaseModel

from investigator.core.models import Document, Usage

T = TypeVar("T", bound=BaseModel)
Effort = Literal["low", "medium", "high"]


@dataclass
class ModelResult(Generic[T]):
    value: T
    usage: Usage


class ModelRefusal(Exception):
    """The model declined the request (stop_reason == "refusal")."""


class ModelOutputError(Exception):
    """The model returned no usable structured output."""


class TruncatedOutput(ModelOutputError):
    """The output hit max_tokens before the structured output was complete."""


class CacheMiss(Exception):
    """Replay mode saw a request that was never recorded."""


class ModelBackend(Protocol):
    name: str

    def extract(
        self, doc: Document, schema: type[T], instructions: str, effort: Effort
    ) -> ModelResult[T]: ...

    def generate(self, instructions: str, inputs: str, effort: Effort) -> ModelResult[str]: ...


class UsageMeter:
    """Wraps a backend and sums the usage of every call it forwards."""

    def __init__(self, inner: ModelBackend):
        self.inner = inner
        self.total = Usage()

    @property
    def name(self) -> str:
        return self.inner.name

    def extract(
        self, doc: Document, schema: type[T], instructions: str, effort: Effort
    ) -> ModelResult[T]:
        result = self.inner.extract(doc, schema, instructions, effort)
        self.total = self.total + result.usage
        return result

    def generate(self, instructions: str, inputs: str, effort: Effort) -> ModelResult[str]:
        result = self.inner.generate(instructions, inputs, effort)
        self.total = self.total + result.usage
        return result
