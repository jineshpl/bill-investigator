import pytest
from pydantic import BaseModel

from investigator.core.backend import CacheMiss, ModelResult
from investigator.core.cache import CachingBackend, backend_from_env
from investigator.core.models import Document, Usage


class S(BaseModel):
    title: str


class S2(BaseModel):
    title: str
    extra: int = 0


class FakeBackend:
    name = "fake"

    def __init__(self):
        self.calls = 0

    def extract(self, doc, schema, instructions, effort):
        self.calls += 1
        return ModelResult(schema(title="T"), Usage(input_tokens=5, output_tokens=2))

    def generate(self, instructions, inputs, effort):
        self.calls += 1
        return ModelResult("text", Usage(input_tokens=1, output_tokens=1))


def make_doc(tmp_path, content=b"abc"):
    p = tmp_path / "d.pdf"
    p.write_bytes(content)
    return Document(id="d", path=p, media_type="application/pdf", pages=[])


def test_replay_hit_returns_stored(tmp_path):
    doc = make_doc(tmp_path)
    rec = FakeBackend()
    r1 = CachingBackend(rec, tmp_path / "c", "record").extract(doc, S, "i", "medium")
    g1 = CachingBackend(rec, tmp_path / "c", "record").generate("i", "x", "low")
    fresh = FakeBackend()
    replay = CachingBackend(fresh, tmp_path / "c", "replay")
    r2 = replay.extract(doc, S, "i", "medium")
    g2 = replay.generate("i", "x", "low")
    assert r2.value == r1.value and r2.usage == r1.usage
    assert g2.value == g1.value
    assert fresh.calls == 0
    assert replay.name == "fake"


def test_replay_miss_raises(tmp_path):
    with pytest.raises(CacheMiss):
        CachingBackend(FakeBackend(), tmp_path / "c", "replay").extract(
            make_doc(tmp_path), S, "i", "medium"
        )


def test_key_changes_with_inputs(tmp_path):
    cache = tmp_path / "c"
    b = CachingBackend(FakeBackend(), cache, "record")
    doc = make_doc(tmp_path)
    b.extract(doc, S, "i", "medium")
    b.extract(doc, S, "other", "medium")
    b.extract(doc, S2, "i", "medium")
    b.extract(doc, S, "i", "high")
    b.extract(make_doc(tmp_path, b"different"), S, "i", "medium")
    assert len(list(cache.glob("*.json"))) == 5


def test_backend_from_env_replay_needs_no_api_key(tmp_path, monkeypatch):
    monkeypatch.delenv("ANTHROPIC_API_KEY", raising=False)
    monkeypatch.setenv("INVESTIGATOR_CACHE_MODE", "replay")
    monkeypatch.setenv("INVESTIGATOR_CACHE_DIR", str(tmp_path))
    b = backend_from_env()
    assert b.name == "claude:claude-opus-5-5"
    with pytest.raises(CacheMiss):
        b.generate("i", "x", "low")
