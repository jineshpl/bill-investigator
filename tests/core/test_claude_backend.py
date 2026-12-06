import base64
from decimal import Decimal
from types import SimpleNamespace

import pytest
from PIL import Image
from pydantic import BaseModel

from investigator.core.backend import ModelRefusal
from investigator.core.claude_backend import ClaudeBackend, compute_usage, document_blocks
from investigator.core.models import Document, Page


class Schema(BaseModel):
    title: str


def resp(stop_reason="end_turn", parsed=None, content=(), inp=10, out=5, **extra_usage):
    return SimpleNamespace(
        stop_reason=stop_reason,
        parsed_output=parsed,
        content=list(content),
        usage=SimpleNamespace(input_tokens=inp, output_tokens=out, **extra_usage),
    )


class StubClient:
    def __init__(self, response):
        self.response = response
        self.kwargs = None
        self.beta = SimpleNamespace(messages=self)

    def parse(self, **kw):
        self.kwargs = kw
        return self.response

    create = parse


def pdf_doc(tmp_path):
    p = tmp_path / "a.pdf"
    p.write_bytes(b"%PDF-fake")
    return Document(id="d", path=p, media_type="application/pdf", pages=[])


def test_claude_extract_builds_request(tmp_path):
    client = StubClient(resp(parsed=Schema(title="x")))
    result = ClaudeBackend(client).extract(pdf_doc(tmp_path), Schema, "instr", "medium")
    kw = client.kwargs
    assert kw["model"] == "claude-opus-5-5"
    assert kw["output_config"] == {"effort": "medium"}
    assert kw["output_format"] is Schema
    assert kw["system"] == "instr"
    assert kw["cache_control"] == {"type": "ephemeral"}
    assert kw["betas"] == ["server-side-fallback-2026-07-01"] and kw["fallbacks"] == "default"
    for bad in ("thinking", "temperature"):
        assert bad not in kw
    first = kw["messages"][0]["content"][0]
    assert first["type"] == "document"
    assert first["source"]["media_type"] == "application/pdf"
    assert base64.b64decode(first["source"]["data"]) == b"%PDF-fake"
    assert kw["messages"][-1]["role"] == "user"
    assert result.value == Schema(title="x")


def test_claude_extract_image_blocks_per_page(tmp_path):
    pages = []
    for n in (1, 2):
        ip = tmp_path / f"p{n}.png"
        Image.new("RGB", (40, 30), "white").save(ip)
        pages.append(Page(doc_id="d", number=n, image_path=ip, text="", text_source="ocr"))
    doc = Document(id="d", path=tmp_path / "x.png", media_type="image/png", pages=pages)
    client = StubClient(resp(parsed=Schema(title="x")))
    ClaudeBackend(client).extract(doc, Schema, "i", "low")
    blocks = client.kwargs["messages"][0]["content"]
    assert [b["type"] for b in blocks] == ["image", "image", "text"]
    assert blocks[0]["source"]["media_type"] == "image/jpeg"


def test_large_image_is_downscaled_and_jpeg_encoded_at_send_time(tmp_path):
    import io

    import numpy as np

    rng = np.random.default_rng(0)
    big = Image.fromarray(rng.integers(0, 255, (3000, 4000, 3), dtype=np.uint8))
    ip = tmp_path / "big.png"
    big.save(ip)
    assert ip.stat().st_size > 5 * 1024 * 1024  # the stored page image stays full size
    page = Page(doc_id="d", number=1, image_path=ip, text="", text_source="ocr")
    doc = Document(id="d", path=tmp_path / "x.jpg", media_type="image/jpeg", pages=[page])
    (block,) = document_blocks(doc)
    assert block["source"]["media_type"] == "image/jpeg"
    sent = base64.b64decode(block["source"]["data"])
    assert len(sent) < 5 * 1024 * 1024
    with Image.open(io.BytesIO(sent)) as im:
        assert im.format == "JPEG"
        assert max(im.size) <= 1568 and max(im.size) == 1568
        assert im.size == (1568, 1176)
    with Image.open(ip) as stored:
        assert stored.size == (4000, 3000)


def test_claude_refusal_raises(tmp_path):
    client = StubClient(resp(stop_reason="refusal"))
    with pytest.raises(ModelRefusal):
        ClaudeBackend(client).extract(pdf_doc(tmp_path), Schema, "i", "medium")
    with pytest.raises(ModelRefusal):
        ClaudeBackend(client).generate("i", "x", "high")


def test_generate_joins_text_blocks():
    blocks = [SimpleNamespace(type="text", text="a"), SimpleNamespace(type="thinking"),
              SimpleNamespace(type="text", text="b")]
    client = StubClient(resp(content=blocks))
    out = ClaudeBackend(client).generate("sys", "user text", "high")
    assert out.value == "ab"
    assert client.kwargs["system"] == "sys"
    assert client.kwargs["messages"] == [{"role": "user", "content": "user text"}]
    assert client.kwargs["output_config"] == {"effort": "high"}
    assert "thinking" not in client.kwargs


def test_cost_computed():
    u = compute_usage("claude-opus-5-5", 1_000_000, 1_000_000)
    assert u.cost_usd == Decimal("24")
    client = StubClient(resp(parsed=Schema(title="x"), inp=1_000_000, out=1_000_000))
    assert ClaudeBackend(client).generate("i", "x", "low").usage.cost_usd == Decimal("24")


def test_cache_tokens_counted_as_input(tmp_path):
    client = StubClient(
        resp(
            parsed=Schema(title="x"),
            inp=500_000,
            out=0,
            cache_creation_input_tokens=300_000,
            cache_read_input_tokens=200_000,
        )
    )
    usage = ClaudeBackend(client).extract(pdf_doc(tmp_path), Schema, "i", "medium").usage
    assert usage.input_tokens == 1_000_000
    assert usage.cost_usd == Decimal("4")


def test_claude_text_plain_block(tmp_path):
    pages = [
        Page(doc_id="u", number=n, image_path=tmp_path / "u.txt", text=t, text_source="pdf")
        for n, t in ((1, "first page"), (2, "second page"))
    ]
    doc = Document(id="u", path=tmp_path / "u.txt", media_type="text/plain", pages=pages)
    client = StubClient(resp(parsed=Schema(title="x")))
    ClaudeBackend(client).extract(doc, Schema, "i", "high")
    blocks = client.kwargs["messages"][0]["content"]
    assert [b["type"] for b in blocks] == ["text", "text"]
    assert blocks[0]["text"] == "first page\n\nsecond page"


def test_max_tokens_without_parsed_output_raises_truncated(tmp_path):
    from investigator.core.backend import ModelOutputError, TruncatedOutput

    client = StubClient(resp(stop_reason="max_tokens", parsed=None))
    with pytest.raises(TruncatedOutput, match="max_tokens"):
        ClaudeBackend(client).extract(pdf_doc(tmp_path), Schema, "i", "medium")
    client = StubClient(resp(stop_reason="end_turn", parsed=None))
    with pytest.raises(ModelOutputError):
        ClaudeBackend(client).extract(pdf_doc(tmp_path), Schema, "i", "medium")
