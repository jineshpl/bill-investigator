from pathlib import Path

import pytest

from investigator.core import registry
from investigator.core.registry import get_module, module_for_kinds, register


class Dummy:
    def __init__(self, id, kinds):
        self.id = id
        self.document_kinds = kinds

    def extraction_schemas(self):
        return {}

    def records_from_extraction(self, doc, extraction):
        return []

    def money_fields(self):
        return {}

    def checks(self):
        return []

    def eval_cases_dir(self):
        return Path(".")


@pytest.fixture(autouse=True)
def isolated_registry():
    saved = dict(registry._REGISTRY)
    registry.clear_registry()
    yield
    registry.clear_registry()
    registry._REGISTRY.update(saved)


def test_module_for_kinds():
    m = Dummy("billing", ["eob", "itemized_bill"])
    register(m)
    assert module_for_kinds({"eob"}) is m
    assert module_for_kinds({"denial_letter"}) is None
    assert module_for_kinds({"unrecognized"}) is None
    assert module_for_kinds(set()) is None


def test_module_for_kinds_prefers_most_coverage():
    a = Dummy("a", ["eob"])
    b = Dummy("b", ["eob", "itemized_bill"])
    register(a)
    register(b)
    assert module_for_kinds({"eob", "itemized_bill"}) is b


def test_register_rules():
    m = Dummy("x", ["eob"])
    register(m)
    register(m)  # same object: no-op
    assert get_module("x") is m
    with pytest.raises(ValueError):
        register(Dummy("x", ["eob"]))
    with pytest.raises(KeyError):
        get_module("nope")


def test_core_does_not_import_modules():
    core = Path(registry.__file__).parent
    offenders = [
        str(p) for p in core.rglob("*.py") if "investigator.modules" in p.read_text()
    ]
    assert offenders == []


def test_all_kinds_sorted_union():
    register(Dummy("a", ["eob", "zeta"]))
    register(Dummy("b", ["eob", "alpha"]))
    assert registry.all_kinds() == ["alpha", "eob", "zeta"]
