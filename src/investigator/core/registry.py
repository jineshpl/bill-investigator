from __future__ import annotations

from investigator.core.module import DisputeModule

UNRECOGNIZED = "unrecognized"

_REGISTRY: dict[str, DisputeModule] = {}


def register(module: DisputeModule) -> None:
    existing = _REGISTRY.get(module.id)
    if existing is module:
        return
    if existing is not None:
        raise ValueError(f"module id already registered: {module.id!r}")
    _REGISTRY[module.id] = module


def get_module(id: str) -> DisputeModule:
    try:
        return _REGISTRY[id]
    except KeyError:
        raise KeyError(f"unknown module: {id!r}") from None


def all_kinds() -> list[str]:
    return sorted({k for m in _REGISTRY.values() for k in m.document_kinds})


def module_for_kinds(kinds: set[str]) -> DisputeModule | None:
    wanted = kinds - {UNRECOGNIZED}
    best: DisputeModule | None = None
    best_n = 0
    for module in _REGISTRY.values():
        n = len(wanted & set(module.document_kinds))
        if n > best_n:
            best, best_n = module, n
    return best


def clear_registry() -> None:
    _REGISTRY.clear()
