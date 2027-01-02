from __future__ import annotations

import json
from pathlib import Path

import pytest

from maraton.memory.engine import MemoryEngine
from maraton.memory.errors import MemoryTransferError, MemoryValidationError


def test_fts5_category_tag_and_pagination(tmp_path: Path) -> None:
    engine = MemoryEngine(root=tmp_path / "memory")
    engine.create_memory(
        category="experience",
        title="fts bir",
        content="sqlite fts5 arama ornegi",
        tags=("fts", "search"),
        importance=80,
    )
    engine.create_memory(
        category="experience",
        title="fts iki",
        content="sqlite fts5 ikinci kayit",
        tags=("fts",),
        importance=40,
    )
    engine.create_memory(
        category="user",
        title="baska",
        content="sqlite fts5 kullanici",
        tags=("fts",),
    )
    hits = engine.search_memory("fts5", category="experience", tags=("search",))
    assert len(hits) == 1
    assert hits[0].title == "fts bir"
    assert len(hits[0].summary) <= 240
    page = engine.search_memory("fts5", category="experience", limit=1, offset=0)
    page2 = engine.search_memory("fts5", category="experience", limit=1, offset=1)
    assert len(page) == 1
    assert len(page2) == 1
    assert page[0].memory_id != page2[0].memory_id
    ranked = engine.search_memory("fts5", category="experience", sort_by="importance")
    assert ranked[0].importance >= ranked[1].importance
    engine.close()


def test_export_excludes_machine_by_default(tmp_path: Path) -> None:
    root = tmp_path / "memory"
    engine = MemoryEngine(root=root)
    engine.create_memory(category="user", title="tercih", content="koyu tema")
    engine.create_memory(category="machine", title="gpu", content="yerel vram")
    document = engine.export_memories(root / "out.json", allowed_root=root)
    categories = {record["category"] for record in document["records"]}
    assert "user" in categories
    assert "machine" not in categories
    assert document["schema_version"] == "maraton-memory-export-v1"
    assert document["manifest"]["sha256"]
    engine.close()


def test_import_dry_run_conflict_and_integrity(tmp_path: Path) -> None:
    source_root = tmp_path / "srcmem"
    source = MemoryEngine(root=source_root)
    source.create_memory(
        category="project", title="hedef", content="faz 5 bellek", memory_id="mem-proj-1"
    )
    export_path = source_root / "pack.json"
    source.export_memories(export_path, allowed_root=source_root)
    source.close()

    target_root = tmp_path / "dstmem"
    target = MemoryEngine(root=target_root)
    incoming = target_root / "pack.json"
    incoming.write_text(export_path.read_text(encoding="utf-8"), encoding="utf-8")
    dry = target.import_memories(incoming, dry_run=True, allowed_root=target_root)
    assert dry.dry_run is True
    assert dry.imported == ("mem-proj-1",)
    assert target.list_memories(category="project") == ()
    done = target.import_memories(incoming, allowed_root=target_root)
    assert done.imported == ("mem-proj-1",)
    again = target.import_memories(incoming, allowed_root=target_root)
    assert again.conflicts == ("mem-proj-1",)
    assert again.imported == ()
    assert target.get_memory("mem-proj-1", touch=False).content == "faz 5 bellek"
    target.close()


def test_export_does_not_overwrite_unimported_package(tmp_path: Path) -> None:
    source_root = tmp_path / "srcmem"
    source = MemoryEngine(root=source_root)
    source.create_memory(
        category="project", title="hedef", content="PORTABLE-IMPORT-19", memory_id="mem-proj-19"
    )
    export_path = source_root / "portable.json"
    source.export_memories(export_path, allowed_root=source_root)
    source.close()

    target_root = tmp_path / "dstmem"
    target = MemoryEngine(root=target_root)
    incoming = target_root / "portable.json"
    incoming.write_text(export_path.read_text(encoding="utf-8"), encoding="utf-8")
    before = incoming.read_text(encoding="utf-8")
    with pytest.raises(MemoryTransferError, match="üzerine yazmaz"):
        target.export_memories(incoming, allowed_root=target_root)
    assert incoming.read_text(encoding="utf-8") == before
    assert "PORTABLE-IMPORT-19" in before
    target.close()


def test_corrupt_json_and_bad_hash_rejected(tmp_path: Path) -> None:
    root = tmp_path / "memory"
    engine = MemoryEngine(root=root)
    bad = root / "bad.json"
    bad.write_text("{not-json", encoding="utf-8")
    with pytest.raises(MemoryTransferError, match="JSON"):
        engine.import_memories(bad, allowed_root=root)
    engine.create_memory(category="user", title="a", content="b")
    good = root / "good.json"
    document = engine.export_memories(good, allowed_root=root)
    document["manifest"]["sha256"] = "0" * 64
    tampered = root / "tampered.json"
    tampered.write_text(json.dumps(document), encoding="utf-8")
    with pytest.raises(MemoryTransferError, match="SHA-256"):
        engine.import_memories(tampered, allowed_root=root)
    engine.close()
