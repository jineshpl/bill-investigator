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


class CacheMiss(Exception):
    """Replay mode saw a request that was never recorded."""


class ModelBackend(Protocol):
    name: str

    def extract(
        self, doc: Document, schema: type[T], instructions: str, effort: Effort
    ) -> ModelResult[T]: ...

    def generate(self, instructions: str, inputs: str, effort: Effort) -> ModelResult[str]: ...
