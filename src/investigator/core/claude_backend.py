from __future__ import annotations

import base64
import hashlib
import io
import json
import sys
from decimal import Decimal
from pathlib import Path
from typing import Any

import anthropic
from PIL import Image

from investigator.core.backend import (
    Effort, ModelOutputError, ModelRefusal, ModelResult, T, TruncatedOutput,
)
from investigator.core.models import Document, Usage

DEFAULT_MODEL = "claude-opus-5-5"
# Dollars per million (input, output) tokens.
PRICES: dict[str, tuple[Decimal, Decimal]] = {
    "claude-opus-5-5": (Decimal("4"), Decimal("20")),
}
FALLBACK_BETA = "server-side-fallback-2026-07-01"
FALLBACKS = "default"
MAX_TOKENS = 16000
USER_TEXT = "Extract per the schema."
# Images are downscaled at send time only; ingest and OCR keep full resolution.
MAX_IMAGE_EDGE = 1568
JPEG_QUALITY = 85


def usage_from_response(model: str, usage: Any) -> Usage:
    # The API's input_tokens excludes cache reads and cache creation; add them in.
    input_tokens = (
        usage.input_tokens
        + (getattr(usage, "cache_creation_input_tokens", 0) or 0)
        + (getattr(usage, "cache_read_input_tokens", 0) or 0)
    )
    return compute_usage(model, input_tokens, usage.output_tokens)


def compute_usage(model: str, input_tokens: int, output_tokens: int) -> Usage:
    in_price, out_price = PRICES[model]
    # Simplified: callers fold cache-read and cache-creation tokens into
    # input_tokens, and all of them are priced at the base input rate
    # (real cache reads are cheaper, cache writes dearer).
    cost = (Decimal(input_tokens) * in_price + Decimal(output_tokens) * out_price) / Decimal(1_000_000)
    return Usage(input_tokens=input_tokens, output_tokens=output_tokens, cost_usd=cost)


def _b64(data: bytes) -> str:
    return base64.standard_b64encode(data).decode("ascii")


def encode_image(path: Path) -> bytes:
    """JPEG bytes of the image with its long edge at most MAX_IMAGE_EDGE pixels."""
    with Image.open(path) as im:
        img = im.convert("RGB")
    if max(img.size) > MAX_IMAGE_EDGE:
        img.thumbnail((MAX_IMAGE_EDGE, MAX_IMAGE_EDGE), Image.Resampling.LANCZOS)
    buf = io.BytesIO()
    img.save(buf, format="JPEG", quality=JPEG_QUALITY)
    return buf.getvalue()


def document_blocks(doc: Document) -> list[dict[str, Any]]:
    if doc.media_type == "application/pdf":
        return [
            {
                "type": "document",
                "source": {
                    "type": "base64",
                    "media_type": "application/pdf",
                    "data": _b64(doc.path.read_bytes()),
                },
            }
        ]
    if doc.media_type in ("image/png", "image/jpeg"):
        return [
            {
                "type": "image",
                "source": {
                    "type": "base64",
                    "media_type": "image/jpeg",
                    "data": _b64(encode_image(page.image_path)),
                },
            }
            for page in doc.pages
        ]
    if doc.media_type == "text/plain":
        return [{"type": "text", "text": doc.joined_text()}]
    raise NotImplementedError(f"media type {doc.media_type} not supported")


def request_fingerprint(doc: Document | None) -> dict[str, Any]:
    """Every request setting that changes the answer, for cache keys.

    With a document, includes the user text and a hash of the content blocks as
    sent (after image downscaling and JPEG encoding), not of the source file.
    """
    fp: dict[str, Any] = {
        "max_tokens": MAX_TOKENS, "betas": [FALLBACK_BETA], "fallbacks": FALLBACKS,
    }
    if doc is not None:
        blocks = json.dumps(document_blocks(doc), sort_keys=True).encode()
        fp["user_text"] = USER_TEXT
        fp["content_sha256"] = hashlib.sha256(blocks).hexdigest()
    return fp


class ClaudeBackend:
    def __init__(self, client: anthropic.Anthropic | None = None, model: str = DEFAULT_MODEL):
        self.client = client or anthropic.Anthropic()
        self.model = model
        self.name = f"claude:{model}"

    @staticmethod
    def request_fingerprint(doc: Document | None) -> dict[str, Any]:
        return request_fingerprint(doc)

    def extract(self, doc: Document, schema: type[T], instructions: str, effort: Effort) -> ModelResult[T]:
        content = [*document_blocks(doc), {"type": "text", "text": USER_TEXT}]
        # No thinking, temperature or prefill: thinking is always adaptive on this model.
        response = self.client.beta.messages.parse(
            model=self.model,
            max_tokens=MAX_TOKENS,
            system=instructions,
            cache_control={"type": "ephemeral"},
            output_config={"effort": effort},
            output_format=schema,
            messages=[{"role": "user", "content": content}],
            betas=[FALLBACK_BETA],
            fallbacks=FALLBACKS,
        )
        if response.stop_reason == "refusal":
            raise ModelRefusal(f"model refused extraction of {doc.id}")
        if response.parsed_output is None:
            if response.stop_reason == "max_tokens":
                raise TruncatedOutput(
                    f"output for {doc.id} hit max_tokens ({MAX_TOKENS}) before it was complete"
                )
            raise ModelOutputError(
                f"no structured output for {doc.id} (stop_reason={response.stop_reason})"
            )
        usage = usage_from_response(self.model, response.usage)
        return ModelResult(value=response.parsed_output, usage=usage)

    def generate(self, instructions: str, inputs: str, effort: Effort) -> ModelResult[str]:
        response = self.client.beta.messages.create(
            model=self.model,
            max_tokens=MAX_TOKENS,
            system=instructions,
            output_config={"effort": effort},
            messages=[{"role": "user", "content": inputs}],
            betas=[FALLBACK_BETA],
            fallbacks=FALLBACKS,
        )
        if response.stop_reason == "refusal":
            raise ModelRefusal("model refused generation")
        text = "".join(b.text for b in response.content if getattr(b, "type", None) == "text")
        usage = usage_from_response(self.model, response.usage)
        return ModelResult(value=text, usage=usage)


if __name__ == "__main__":
    from pydantic import BaseModel

    from investigator.core.cache import backend_from_env
    from investigator.core.ingest import ingest

    class Title(BaseModel):
        title: str

    path = Path(sys.argv[1])
    document = ingest(path, "smoke", Path("work"))
    result = backend_from_env().extract(document, Title, "Return the document's title.", "medium")
    print(result.value)
    print(f"cost: ${result.usage.cost_usd}")
