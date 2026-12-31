from __future__ import annotations

from pathlib import Path

import pytest

from maraton.memory.engine import MemoryEngine
from maraton.memory.errors import MemoryNotFoundError, MemoryValidationError
from maraton.memory.models import MemoryCategory, MemoryStatus, SkillLifecycle


def _engine(tmp_path: Path) -> MemoryEngine:
    return MemoryEngine(root=tmp_path / "memory")


def test_create_all_seven_categories(tmp_path: Path) -> None:
    engine = _engine(tmp_path)
    ids = []
    for category in MemoryCategory:
        record = engine.create_memory(
            category=category,
            title=f"{category.value} title",
            content=f"{category.value} content unique",
            tags=(category.value,),
            source="test",
        )
        ids.append(record.memory_id)
        assert record.category is category
        assert record.version == 1
        assert record.status is MemoryStatus.ACTIVE
    assert len(set(ids)) == 7
    engine.close()


def test_category_isolation_and_user_machine_split(tmp_path: Path) -> None:
    engine = _engine(tmp_path)
    user = engine.create_memory(
        category="user", title="dil", content="kullanici turkce ister", tags=("pref",)
    )
    machine = engine.create_memory(
        category="machine", title="gpu", content="rtx 4050 laptop", tags=("hw",)
    )
    user_hits = engine.search_memory("turkce", category="user")
    machine_hits = engine.search_memory("turkce", category="machine")
    assert [hit.memory_id for hit in user_hits] == [user.memory_id]
    assert machine_hits == ()
    assert engine.list_memories(category="machine")[0].memory_id == machine.memory_id
    assert all(item.category is MemoryCategory.USER for item in engine.list_memories(category="user"))
    engine.close()


def test_update_increments_version_and_history_rollback(tmp_path: Path) -> None:
    engine = _engine(tmp_path)
    created = engine.create_memory(
        category="project", title="mimari", content="tek karar merkezi", tags=("arch",)
    )
    updated = engine.update_memory(created.memory_id, content="tek karar merkezi ve gateway")
    assert updated.version == 2
    history = engine.get_memory_history(created.memory_id)
    assert [item.version for item in history] == [1, 2]
    assert history[0].content == "tek karar merkezi"
    rolled = engine.rollback_memory(created.memory_id, 1)
    assert rolled.version == 3
    assert rolled.content == "tek karar merkezi"
    engine.close()


def test_archive_soft_delete_and_restore(tmp_path: Path) -> None:
    engine = _engine(tmp_path)
    record = engine.create_memory(category="tool", title="registry", content="arac kaydi")
    archived = engine.archive_memory(record.memory_id)
    assert archived.status is MemoryStatus.ARCHIVED
    deleted = engine.delete_memory(record.memory_id)
    assert deleted.status is MemoryStatus.DELETED
    with pytest.raises(MemoryNotFoundError):
        engine.get_memory(record.memory_id)
    restored = engine.restore_memory(record.memory_id)
    assert restored.status is MemoryStatus.ACTIVE
    engine.close()


def test_persistence_across_reopen(tmp_path: Path) -> None:
    root = tmp_path / "memory"
    engine = MemoryEngine(root=root)
    record = engine.create_memory(category="user", title="kalici", content="yeniden acilis")
    engine.close()
    reopened = MemoryEngine(root=root)
    loaded = reopened.get_memory(record.memory_id, touch=False)
    assert loaded.content == "yeniden acilis"
    reopened.close()


def test_invalid_fields_rejected(tmp_path: Path) -> None:
    engine = _engine(tmp_path)
    with pytest.raises(MemoryValidationError, match="confidence"):
        engine.create_memory(category="user", title="a", content="b", confidence=1.5)
    with pytest.raises(MemoryValidationError, match="importance"):
        engine.create_memory(category="user", title="a", content="b", importance=101)
    with pytest.raises(MemoryValidationError, match="status"):
        engine.create_memory(category="user", title="a", content="b", status="retired")
    with pytest.raises(MemoryValidationError, match="kategori"):
        engine.create_memory(category="other", title="a", content="b")
    with pytest.raises(MemoryValidationError, match="boş"):
        engine.create_memory(category="user", title=" ", content="b")
    engine.close()


def test_duplicate_memory_id_rejected(tmp_path: Path) -> None:
    engine = _engine(tmp_path)
    engine.create_memory(
        category="user", title="bir", content="kayit", memory_id="mem-fixed-1"
    )
    with pytest.raises(MemoryValidationError, match="zaten var"):
        engine.create_memory(
            category="machine", title="iki", content="kayit", memory_id="mem-fixed-1"
        )
    engine.close()


def test_transaction_rollback_on_failed_import(tmp_path: Path, monkeypatch: pytest.MonkeyPatch) -> None:
    engine = _engine(tmp_path)
    engine.create_memory(
        category="user", title="once", content="korunacak kayit", memory_id="mem-keep"
    )
    export_path = tmp_path / "memory" / "export.json"
    engine.export_memories(export_path, categories=["user"], allowed_root=tmp_path / "memory")
    original_insert = engine._insert_record
    calls = {"n": 0}

    def flaky(record):
        calls["n"] += 1
        if calls["n"] >= 1:
            raise RuntimeError("forced")
        return original_insert(record)

    # import a new id then fail
    payload = export_path.read_text(encoding="utf-8")
    engine.close()

    other_root = tmp_path / "other"
    target = MemoryEngine(root=other_root)
    src = other_root / "in.json"
    src.write_text(payload, encoding="utf-8")

    def boom(record):
        raise RuntimeError("forced")

    monkeypatch.setattr(target, "_insert_record", boom)
    from maraton.memory.errors import MemoryTransferError

    with pytest.raises(MemoryTransferError):
        target.import_memories(src, allowed_root=other_root)
    assert target.list_memories(category="user") == ()
    target.close()


def test_skill_lifecycle_and_untested_cannot_activate(tmp_path: Path) -> None:
    engine = _engine(tmp_path)
    skill = engine.create_memory(
        category="skill",
        title="hash dogrulama",
        content="dosya hash kontrolu",
        metadata={"skill_lifecycle": SkillLifecycle.CANDIDATE.value},
    )
    with pytest.raises(MemoryValidationError, match="active"):
        engine.transition_skill(skill.memory_id, SkillLifecycle.ACTIVE)
    testing = engine.transition_skill(skill.memory_id, SkillLifecycle.TESTING)
    assert testing.metadata["skill_lifecycle"] == "testing"
    with pytest.raises(MemoryValidationError, match="kanıt"):
        engine.transition_skill(skill.memory_id, SkillLifecycle.VERIFIED)
    verified = engine.transition_skill(
        skill.memory_id, SkillLifecycle.VERIFIED, evidence="unit-test-pass"
    )
    active = engine.transition_skill(skill.memory_id, SkillLifecycle.ACTIVE)
    assert verified.metadata["skill_lifecycle"] == "verified"
    assert active.metadata["skill_lifecycle"] == "active"
    engine.close()


def test_experience_does_not_become_verified_skill(tmp_path: Path) -> None:
    engine = _engine(tmp_path)
    failure = engine.record_experience_failure(
        title="gateway denemesi",
        error="timeout",
        tools_used=("observe.status",),
        cause="yanlis varsayim",
        attempted_solution="yeniden dene",
        outcome="basarisiz",
        lesson="once durumu dogrula",
    )
    success = engine.record_experience_success(
        title="hash kontrolu",
        method="sha256",
        evidence="digest eslesti",
        conditions="proje ici dosya",
    )
    assert failure.metadata["verified_skill"] is False
    assert success.metadata["verified_skill"] is False
    assert engine.list_memories(category="skill") == ()
    engine.close()
