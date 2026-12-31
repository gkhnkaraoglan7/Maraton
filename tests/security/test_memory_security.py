from __future__ import annotations

from pathlib import Path

import pytest

from maraton.memory.engine import MemoryEngine
from maraton.memory.errors import MemoryTransferError, MemoryValidationError


def test_path_traversal_rejected(tmp_path: Path) -> None:
    root = tmp_path / "memory"
    engine = MemoryEngine(root=root)
    with pytest.raises(MemoryValidationError, match="traversal"):
        engine.export_memories(root / ".." / "escape.json", allowed_root=root)
    outside = tmp_path / "outside.json"
    outside.write_text("{}", encoding="utf-8")
    with pytest.raises((MemoryValidationError, MemoryTransferError)):
        engine.import_memories(outside, allowed_root=root)
    engine.close()


def test_sql_injection_attempts_do_not_break_store(tmp_path: Path) -> None:
    engine = MemoryEngine(root=tmp_path / "memory")
    record = engine.create_memory(
        category="user",
        title="guvenli",
        content="parametreli sorgu",
        memory_id="mem-safe-1",
    )
    hits = engine.search_memory("'; DROP TABLE memories; --")
    assert isinstance(hits, tuple)
    loaded = engine.get_memory(record.memory_id, touch=False)
    assert loaded.title == "guvenli"
    engine.close()


def test_secret_like_content_not_stored(tmp_path: Path) -> None:
    engine = MemoryEngine(root=tmp_path / "memory")
    with pytest.raises(MemoryValidationError, match="sır"):
        engine.create_memory(
            category="user",
            title="hesap",
            content="password=super-secret-value",
        )
    uncertain = engine.create_memory(
        category="user",
        title="not",
        content="kullanici password alanini sonra dolduracak",
    )
    assert uncertain.metadata.get("sensitivity") == "uncertain"
    engine.close()


def test_memory_module_does_not_execute_tools_or_models() -> None:
    root = Path(__file__).resolve().parents[2] / "src" / "maraton" / "memory"
    text = "\n".join(path.read_text(encoding="utf-8") for path in root.glob("*.py"))
    assert "llama" not in text
    assert "subprocess" not in text
    assert "ToolGateway" not in text
