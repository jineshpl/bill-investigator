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


def test_text_plain_key_uses_page_text_not_file(tmp_path):
    from investigator.core.models import Page

    def text_doc(text):
        page = Page(doc_id="u", number=1, image_path=tmp_path / "u.txt", text=text, text_source="pdf")
        return Document(id="u", path=tmp_path / "nonexistent.txt", media_type="text/plain", pages=[page])

    inner = FakeBackend()
    b = CachingBackend(inner, tmp_path / "c", "record")
    b.extract(text_doc("alpha"), S, "i", "high")  # path does not exist on disk
    b.extract(text_doc("alpha"), S, "i", "high")
    assert inner.calls == 1
    b.extract(text_doc("beta"), S, "i", "high")
    assert inner.calls == 2


def test_default_cache_dir_is_user_cache_not_repo(tmp_path, monkeypatch):
    from investigator.core.cache import default_cache_dir

    monkeypatch.delenv("INVESTIGATOR_CACHE_DIR", raising=False)
    monkeypatch.setenv("XDG_CACHE_HOME", str(tmp_path / "xdg"))
    assert default_cache_dir() == tmp_path / "xdg" / "bill-investigator" / "cassettes"
    assert backend_from_env("replay").cache_dir == default_cache_dir()
    monkeypatch.delenv("XDG_CACHE_HOME")
    monkeypatch.setenv("HOME", str(tmp_path / "home"))
    assert default_cache_dir() == tmp_path / "home" / ".cache" / "bill-investigator" / "cassettes"


def test_cache_dir_env_and_argument_override(tmp_path, monkeypatch):
    monkeypatch.setenv("INVESTIGATOR_CACHE_DIR", str(tmp_path / "env"))
    assert backend_from_env("replay").cache_dir == tmp_path / "env"
    assert backend_from_env("replay", cache_dir=tmp_path / "arg").cache_dir == tmp_path / "arg"


def _claude_key(tmp_path, doc, monkeypatch, **patch):
    """The cache key the Claude backend would use, read from the replay miss."""
    import investigator.core.claude_backend as cb

    for name, value in patch.items():
        monkeypatch.setattr(cb, name, value)
    monkeypatch.delenv("ANTHROPIC_API_KEY", raising=False)
    b = backend_from_env("replay", cache_dir=tmp_path / "c")
    with pytest.raises(CacheMiss) as e:
        b.extract(doc, S, "i", "medium")
    monkeypatch.undo()
    return str(e.value).split()[4]


def _image_doc(tmp_path):
    from PIL import Image

    from investigator.core.models import Page

    ip = tmp_path / "page-1.png"
    Image.new("RGB", (64, 48), "white").save(ip)
    page = Page(doc_id="d", number=1, image_path=ip, text="", text_source="ocr")
    return Document(id="d", path=tmp_path / "photo.jpg", media_type="image/jpeg", pages=[page])


def test_claude_key_covers_request_settings(tmp_path, monkeypatch):
    doc = make_doc(tmp_path)
    base = _claude_key(tmp_path, doc, monkeypatch)
    assert _claude_key(tmp_path, doc, monkeypatch) == base
    assert _claude_key(tmp_path, doc, monkeypatch, MAX_TOKENS=8000) != base
    assert _claude_key(tmp_path, doc, monkeypatch, USER_TEXT="Something else.") != base
    assert _claude_key(tmp_path, doc, monkeypatch, FALLBACK_BETA="other-beta") != base
    assert _claude_key(tmp_path, doc, monkeypatch, FALLBACKS="none") != base


def test_claude_key_hashes_the_image_bytes_actually_sent(tmp_path, monkeypatch):
    doc = _image_doc(tmp_path)
    base = _claude_key(tmp_path, doc, monkeypatch)
    # Same source file, different encoding at send time: a different request.
    assert _claude_key(tmp_path, doc, monkeypatch, JPEG_QUALITY=40) != base
    # The source file is not what is hashed: a re-save that encodes the same is the same key.
    doc.path.write_bytes(b"source bytes are not sent")
    assert _claude_key(tmp_path, doc, monkeypatch) == base
