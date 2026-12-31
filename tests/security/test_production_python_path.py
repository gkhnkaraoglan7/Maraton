"""Üretim başlangıcı Python Policy/Gateway/Memory karar motorunu kullanmaz."""

from __future__ import annotations

import ast
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
MAIN = ROOT / "src" / "maraton" / "main.py"
ENTRY = ROOT / "src" / "maraton" / "__main__.py"
FORBIDDEN = {
    "maraton.policy",
    "maraton.policy.engine",
    "maraton.tools",
    "maraton.tools.gateway",
    "maraton.memory",
    "maraton.memory.engine",
}


def _imported_modules(path: Path) -> set[str]:
    tree = ast.parse(path.read_text(encoding="utf-8"))
    names: set[str] = set()
    for node in ast.walk(tree):
        if isinstance(node, ast.Import):
            names.update(alias.name for alias in node.names)
        elif isinstance(node, ast.ImportFrom) and node.module:
            names.add(node.module)
    return names


def test_production_entry_does_not_import_python_decision_engines() -> None:
    for path in (MAIN, ENTRY):
        imported = _imported_modules(path)
        leaked = imported & FORBIDDEN
        assert not leaked, f"{path} üretim yolunda yasak import: {sorted(leaked)}"
    source = MAIN.read_text(encoding="utf-8")
    assert "execv" in source
    assert "PolicyEngine" not in source
    assert "ToolGateway" not in source
    assert "MemoryEngine" not in source


def test_python_reference_engines_are_not_imported_by_verify_client() -> None:
    verify_root = ROOT / "src" / "maraton" / "verify"
    for path in verify_root.glob("*.py"):
        imported = _imported_modules(path)
        leaked = {name for name in imported if name.startswith("maraton.policy") or name.startswith("maraton.tools") or name.startswith("maraton.memory")}
        assert not leaked, f"{path} verification istemcisi karar motoru import ediyor: {sorted(leaked)}"
