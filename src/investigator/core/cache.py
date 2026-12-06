from __future__ import annotations

import hashlib
import json
import os
from pathlib import Path
from typing import Literal

from pydantic import BaseModel

from investigator.core.backend import CacheMiss, Effort, ModelBackend, ModelResult, T
from investigator.core.models import Document, Usage

Mode = Literal["live", "record", "replay"]


class ConfigError(ValueError):
    """Bad configuration from the environment; the message is human-readable."""


def _digest(parts: list) -> str:
    blob = json.dumps(parts, sort_keys=True, default=str)
    return hashlib.sha256(blob.encode()).hexdigest()


class CachingBackend:
    def __init__(self, inner: ModelBackend, cache_dir: Path, mode: Mode):
        self.inner = inner
        self.cache_dir = Path(cache_dir)
        self.mode = mode

    @property
    def name(self) -> str:
        return self.inner.name

    def _path(self, key: str) -> Path:
        return self.cache_dir / f"{key}.json"

    def _load(self, key: str) -> dict | None:
        if self.mode == "live":
            return None
        p = self._path(key)
        if p.exists():
            return json.loads(p.read_text())
        if self.mode == "replay":
            raise CacheMiss(
                f"no recorded response for {p.name}; "
                "use --cache-mode live (or record) to call the API"
            )
        return None

    def _store(self, key: str, value, usage: Usage) -> None:
        if self.mode != "record":
            return
        self.cache_dir.mkdir(parents=True, exist_ok=True)
        self._path(key).write_text(
            json.dumps({"value": value, "usage": usage.model_dump(mode="json")}, indent=2)
        )

    def extract(self, doc: Document, schema: type[T], instructions: str, effort: Effort) -> ModelResult[T]:
        if doc.media_type == "text/plain":
            # Synthetic text documents have no file on disk: key on their content.
            content = doc.joined_text().encode()
        else:
            content = doc.path.read_bytes()
        key = _digest(
            [self.name, schema.model_json_schema(), instructions, effort,
             hashlib.sha256(content).hexdigest()]
        )
        hit = self._load(key)
        if hit is not None:
            return ModelResult(schema.model_validate(hit["value"]), Usage.model_validate(hit["usage"]))
        result = self.inner.extract(doc, schema, instructions, effort)
        self._store(key, result.value.model_dump(mode="json"), result.usage)
        return result

    def generate(self, instructions: str, inputs: str, effort: Effort) -> ModelResult[str]:
        key = _digest([self.name, "generate", instructions, inputs, effort])
        hit = self._load(key)
        if hit is not None:
            return ModelResult(hit["value"], Usage.model_validate(hit["usage"]))
        result = self.inner.generate(instructions, inputs, effort)
        self._store(key, result.value, result.usage)
        return result


class _LazyClaude:
    """Builds ClaudeBackend on first use, so replay never needs an API key."""

    def __init__(self) -> None:
        from investigator.core.claude_backend import DEFAULT_MODEL

        self.name = f"claude:{DEFAULT_MODEL}"
        self._inner = None

    def _get(self):
        if self._inner is None:
            from investigator.core.claude_backend import ClaudeBackend

            self._inner = ClaudeBackend()
        return self._inner

    def extract(self, doc, schema, instructions, effort):
        return self._get().extract(doc, schema, instructions, effort)

    def generate(self, instructions, inputs, effort):
        return self._get().generate(instructions, inputs, effort)


def default_cache_dir() -> Path:
    """Per-user cache for recorded responses: $XDG_CACHE_HOME or ~/.cache."""
    base = os.environ.get("XDG_CACHE_HOME") or Path.home() / ".cache"
    return Path(base) / "bill-investigator" / "cassettes"


def backend_from_env(mode: str | None = None, cache_dir: Path | None = None) -> CachingBackend:
    """Claude behind a response cache.

    The cache dir is `cache_dir`, else $INVESTIGATOR_CACHE_DIR, else the user cache
    dir. Only the eval passes the repo's tests/cassettes.
    """
    mode = mode or os.environ.get("INVESTIGATOR_CACHE_MODE", "replay")
    if mode not in ("live", "record", "replay"):
        raise ConfigError(
            f"bad INVESTIGATOR_CACHE_MODE {mode!r}: use live, record or replay"
        )
    cache_dir = Path(cache_dir or os.environ.get("INVESTIGATOR_CACHE_DIR") or default_cache_dir())
    return CachingBackend(_LazyClaude(), cache_dir, mode)
