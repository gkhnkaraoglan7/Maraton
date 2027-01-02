"""Kalıcı bellek motoru. SQLite ana kaynaktır. Rutin işlemler onay istemez."""

from __future__ import annotations

import fcntl
import json
import sqlite3
import uuid
from pathlib import Path
from typing import Any, Iterable

from maraton.memory.errors import (
    MemoryNotFoundError,
    MemoryStorageError,
    MemoryValidationError,
)
from maraton.memory.models import (
    MemoryCategory,
    MemoryRecord,
    MemoryStatus,
    SearchHit,
    SkillLifecycle,
)
from maraton.memory.schema import apply_migrations, check_integrity
from maraton.memory.validation import (
    MAX_CONTENT,
    MAX_TITLE,
    fts_query,
    reject_confirmed_secrets,
    require_category,
    require_confidence,
    require_importance,
    require_memory_id,
    require_metadata,
    require_skill_lifecycle,
    require_status,
    require_tags,
    require_text,
    utc_now,
)

DEFAULT_MEMORY_ROOT = Path(__file__).resolve().parents[3] / "data" / "memory"
SORT_COLUMNS = {
    "importance": "importance DESC",
    "confidence": "confidence DESC",
    "last_accessed_at": "last_accessed_at DESC",
    "updated_at": "updated_at DESC",
}
SKILL_TRANSITIONS = {
    SkillLifecycle.CANDIDATE: {SkillLifecycle.TESTING, SkillLifecycle.DEPRECATED},
    SkillLifecycle.TESTING: {
        SkillLifecycle.VERIFIED,
        SkillLifecycle.CANDIDATE,
        SkillLifecycle.DEPRECATED,
    },
    SkillLifecycle.VERIFIED: {SkillLifecycle.ACTIVE, SkillLifecycle.DEPRECATED},
    SkillLifecycle.ACTIVE: {SkillLifecycle.DEPRECATED},
    SkillLifecycle.DEPRECATED: set(),
}


class MemoryEngine:
    def __init__(
        self,
        root: str | Path | None = None,
        *,
        db_path: str | Path | None = None,
    ) -> None:
        self.root = Path(root) if root is not None else DEFAULT_MEMORY_ROOT
        self.db_path = (
            Path(db_path) if db_path is not None else self.root / "index" / "maraton_memory.sqlite3"
        )
        self._ensure_layout()
        self._lock_file = self._acquire_writer_lock()
        self._connection = sqlite3.connect(self.db_path)
        self._connection.row_factory = sqlite3.Row
        apply_migrations(self._connection)
        self._connection.commit()

    def _acquire_writer_lock(self):
        lock_path = self.root / "index" / "writer.lock"
        handle = open(lock_path, "a+", encoding="utf-8")
        try:
            fcntl.flock(handle.fileno(), fcntl.LOCK_EX | fcntl.LOCK_NB)
        except BlockingIOError as exc:
            handle.close()
            raise MemoryStorageError(
                "MemoryEngine yazıcı kilidi alınamadı; eşzamanlı yazma yasaktır"
            ) from exc
        return handle

    def close(self) -> None:
        self._connection.close()
        if getattr(self, "_lock_file", None) is not None:
            try:
                fcntl.flock(self._lock_file.fileno(), fcntl.LOCK_UN)
            finally:
                self._lock_file.close()
                self._lock_file = None

    def __enter__(self) -> MemoryEngine:
        return self

    def __exit__(self, *_exc: object) -> None:
        self.close()

    def create_memory(
        self,
        *,
        category: str | MemoryCategory,
        title: str,
        content: str,
        tags: Iterable[str] | None = None,
        source: str = "user",
        confidence: float = 0.5,
        importance: int = 50,
        metadata: dict[str, Any] | None = None,
        memory_id: str | None = None,
        status: str | MemoryStatus = MemoryStatus.ACTIVE,
    ) -> MemoryRecord:
        parsed_category = require_category(category)
        parsed_status = require_status(status)
        record_id = require_memory_id(memory_id or f"mem-{uuid.uuid4().hex}")
        clean_title = require_text(title, field="title", max_len=MAX_TITLE)
        clean_content = require_text(content, field="content", max_len=MAX_CONTENT)
        clean_tags = require_tags(list(tags) if tags is not None else [])
        clean_source = require_text(source, field="source", max_len=120)
        clean_confidence = require_confidence(confidence)
        clean_importance = require_importance(importance)
        clean_metadata = require_metadata(metadata)
        finding = reject_confirmed_secrets(
            clean_title, clean_content, json.dumps(clean_metadata, ensure_ascii=True)
        )
        if finding == "uncertain":
            clean_metadata.setdefault("sensitivity", "uncertain")
        if parsed_category is MemoryCategory.SKILL:
            lifecycle = clean_metadata.get("skill_lifecycle", SkillLifecycle.CANDIDATE.value)
            parsed_lifecycle = require_skill_lifecycle(lifecycle)
            if parsed_lifecycle is SkillLifecycle.ACTIVE:
                raise MemoryValidationError("test edilmemiş skill active olamaz")
            clean_metadata["skill_lifecycle"] = parsed_lifecycle.value
        now = utc_now()
        record = MemoryRecord(
            memory_id=record_id,
            category=parsed_category,
            title=clean_title,
            content=clean_content,
            tags=clean_tags,
            source=clean_source,
            confidence=clean_confidence,
            created_at=now,
            updated_at=now,
            last_accessed_at=now,
            access_count=0,
            importance=clean_importance,
            status=parsed_status,
            version=1,
            metadata=clean_metadata,
        )
        try:
            with self._connection:
                self._insert_record(record)
                self._store_version(record)
                self._upsert_fts(record)
        except sqlite3.IntegrityError as exc:
            raise MemoryValidationError("memory_id zaten var") from exc
        return record

    def get_memory(
        self, memory_id: str, *, include_deleted: bool = False, touch: bool = True
    ) -> MemoryRecord:
        record_id = require_memory_id(memory_id)
        record = self._load(record_id)
        if record.status is MemoryStatus.DELETED and not include_deleted:
            raise MemoryNotFoundError(record_id)
        if touch:
            now = utc_now()
            with self._connection:
                self._connection.execute(
                    """
                    UPDATE memories
                    SET last_accessed_at = ?, access_count = access_count + 1
                    WHERE memory_id = ?
                    """,
                    (now, record_id),
                )
            record = self._load(record_id)
        return record

    def update_memory(
        self,
        memory_id: str,
        *,
        title: str | None = None,
        content: str | None = None,
        tags: Iterable[str] | None = None,
        source: str | None = None,
        confidence: float | None = None,
        importance: int | None = None,
        metadata: dict[str, Any] | None = None,
        status: str | MemoryStatus | None = None,
    ) -> MemoryRecord:
        current = self.get_memory(memory_id, include_deleted=True, touch=False)
        if current.status is MemoryStatus.DELETED:
            raise MemoryValidationError("silinmiş kayıt güncellenemez")
        new_metadata = require_metadata(metadata if metadata is not None else current.metadata)
        if current.category is MemoryCategory.SKILL:
            old_life = current.metadata.get("skill_lifecycle", SkillLifecycle.CANDIDATE.value)
            new_life = new_metadata.get("skill_lifecycle", old_life)
            if new_life != old_life:
                raise MemoryValidationError("skill yaşam döngüsü transition_skill ile değişir")
            new_metadata["skill_lifecycle"] = old_life
        updated = MemoryRecord(
            memory_id=current.memory_id,
            category=current.category,
            title=require_text(title, field="title", max_len=MAX_TITLE)
            if title is not None
            else current.title,
            content=require_text(content, field="content", max_len=MAX_CONTENT)
            if content is not None
            else current.content,
            tags=require_tags(list(tags)) if tags is not None else current.tags,
            source=require_text(source, field="source", max_len=120)
            if source is not None
            else current.source,
            confidence=require_confidence(confidence)
            if confidence is not None
            else current.confidence,
            created_at=current.created_at,
            updated_at=utc_now(),
            last_accessed_at=current.last_accessed_at,
            access_count=current.access_count,
            importance=require_importance(importance)
            if importance is not None
            else current.importance,
            status=require_status(status) if status is not None else current.status,
            version=current.version + 1,
            metadata=new_metadata,
        )
        finding = reject_confirmed_secrets(
            updated.title, updated.content, json.dumps(updated.metadata, ensure_ascii=True)
        )
        if finding == "uncertain":
            updated.metadata.setdefault("sensitivity", "uncertain")
        with self._connection:
            self._store_version(current)
            self._update_record(updated)
            self._upsert_fts(updated)
        return updated

    def archive_memory(self, memory_id: str) -> MemoryRecord:
        return self.update_memory(memory_id, status=MemoryStatus.ARCHIVED)

    def restore_memory(self, memory_id: str) -> MemoryRecord:
        current = self.get_memory(memory_id, include_deleted=True, touch=False)
        if current.status is MemoryStatus.ACTIVE:
            return current
        restored = MemoryRecord(
            memory_id=current.memory_id,
            category=current.category,
            title=current.title,
            content=current.content,
            tags=current.tags,
            source=current.source,
            confidence=current.confidence,
            created_at=current.created_at,
            updated_at=utc_now(),
            last_accessed_at=current.last_accessed_at,
            access_count=current.access_count,
            importance=current.importance,
            status=MemoryStatus.ACTIVE,
            version=current.version + 1,
            metadata=dict(current.metadata),
        )
        with self._connection:
            self._store_version(current)
            self._update_record(restored)
            self._upsert_fts(restored)
        return restored

    def delete_memory(self, memory_id: str) -> MemoryRecord:
        current = self.get_memory(memory_id, include_deleted=True, touch=False)
        if current.status is MemoryStatus.DELETED:
            return current
        deleted = MemoryRecord(
            memory_id=current.memory_id,
            category=current.category,
            title=current.title,
            content=current.content,
            tags=current.tags,
            source=current.source,
            confidence=current.confidence,
            created_at=current.created_at,
            updated_at=utc_now(),
            last_accessed_at=current.last_accessed_at,
            access_count=current.access_count,
            importance=current.importance,
            status=MemoryStatus.DELETED,
            version=current.version + 1,
            metadata=dict(current.metadata),
        )
        with self._connection:
            self._store_version(current)
            self._update_record(deleted)
            self._connection.execute(
                "DELETE FROM memories_fts WHERE memory_id = ?", (current.memory_id,)
            )
        return deleted

    def search_memory(
        self,
        query: str | None = None,
        *,
        category: str | MemoryCategory | None = None,
        tags: Iterable[str] | None = None,
        status: str | MemoryStatus | None = MemoryStatus.ACTIVE,
        sort_by: str = "updated_at",
        limit: int = 20,
        offset: int = 0,
    ) -> tuple[SearchHit, ...]:
        if sort_by not in SORT_COLUMNS:
            raise MemoryValidationError("geçersiz sıralama")
        if isinstance(limit, bool) or not isinstance(limit, int) or limit < 1 or limit > 100:
            raise MemoryValidationError("geçersiz limit")
        if isinstance(offset, bool) or not isinstance(offset, int) or offset < 0:
            raise MemoryValidationError("geçersiz offset")
        clauses = ["1 = 1"]
        params: list[Any] = []
        if category is not None:
            clauses.append("m.category = ?")
            params.append(require_category(category).value)
        if status is not None:
            clauses.append("m.status = ?")
            params.append(require_status(status).value)
        match_text = ""
        if query:
            match = fts_query(query)
            if match is None:
                return ()
            clauses.append("memories_fts MATCH ?")
            params.append(match)
            match_text = query
        sql = f"""
            SELECT m.*
            FROM memories AS m
            {"JOIN memories_fts ON memories_fts.memory_id = m.memory_id" if query else ""}
            WHERE {" AND ".join(clauses)}
            ORDER BY m.{SORT_COLUMNS[sort_by]}
            LIMIT ? OFFSET ?
        """
        params.extend([limit, offset])
        rows = self._connection.execute(sql, params).fetchall()
        wanted_tags = set(require_tags(list(tags))) if tags is not None else set()
        hits: list[SearchHit] = []
        for row in rows:
            record = self._row_to_record(row)
            if wanted_tags and not wanted_tags.issubset(set(record.tags)):
                continue
            hits.append(
                SearchHit(
                    memory_id=record.memory_id,
                    category=record.category.value,
                    title=record.title,
                    summary=record.content[:240],
                    tags=record.tags,
                    status=record.status.value,
                    importance=record.importance,
                    confidence=record.confidence,
                    updated_at=record.updated_at,
                    last_accessed_at=record.last_accessed_at,
                    match=match_text,
                )
            )
        return tuple(hits)

    def list_memories(
        self,
        *,
        category: str | MemoryCategory | None = None,
        status: str | MemoryStatus | None = MemoryStatus.ACTIVE,
        limit: int = 50,
        offset: int = 0,
    ) -> tuple[MemoryRecord, ...]:
        hits = self.search_memory(
            None,
            category=category,
            status=status,
            sort_by="updated_at",
            limit=min(limit, 100),
            offset=offset,
        )
        return tuple(self.get_memory(hit.memory_id, touch=False) for hit in hits)

    def get_memory_history(self, memory_id: str) -> tuple[MemoryRecord, ...]:
        record_id = require_memory_id(memory_id)
        self._load(record_id)
        rows = self._connection.execute(
            """
            SELECT snapshot_json FROM memory_versions
            WHERE memory_id = ?
            ORDER BY version ASC
            """,
            (record_id,),
        ).fetchall()
        history = [self._snapshot_to_record(json.loads(row["snapshot_json"])) for row in rows]
        current = self._load(record_id)
        if not history or history[-1].version != current.version:
            history.append(current)
        return tuple(history)

    def rollback_memory(self, memory_id: str, version: int) -> MemoryRecord:
        if isinstance(version, bool) or not isinstance(version, int) or version < 1:
            raise MemoryValidationError("geçersiz version")
        current = self.get_memory(memory_id, include_deleted=True, touch=False)
        row = self._connection.execute(
            """
            SELECT snapshot_json FROM memory_versions
            WHERE memory_id = ? AND version = ?
            """,
            (current.memory_id, version),
        ).fetchone()
        if row is None:
            raise MemoryNotFoundError(f"{memory_id}@{version}")
        snapshot = self._snapshot_to_record(json.loads(row["snapshot_json"]))
        restored = MemoryRecord(
            memory_id=current.memory_id,
            category=current.category,
            title=snapshot.title,
            content=snapshot.content,
            tags=snapshot.tags,
            source=snapshot.source,
            confidence=snapshot.confidence,
            created_at=current.created_at,
            updated_at=utc_now(),
            last_accessed_at=current.last_accessed_at,
            access_count=current.access_count,
            importance=snapshot.importance,
            status=snapshot.status,
            version=current.version + 1,
            metadata=dict(snapshot.metadata),
        )
        with self._connection:
            self._store_version(current)
            self._update_record(restored)
            if restored.status is MemoryStatus.DELETED:
                self._connection.execute(
                    "DELETE FROM memories_fts WHERE memory_id = ?", (restored.memory_id,)
                )
            else:
                self._upsert_fts(restored)
        return restored

    def transition_skill(
        self,
        memory_id: str,
        new_state: str | SkillLifecycle,
        *,
        evidence: str | None = None,
    ) -> MemoryRecord:
        current = self.get_memory(memory_id, touch=False)
        if current.category is not MemoryCategory.SKILL:
            raise MemoryValidationError("kayıt skill değil")
        target = require_skill_lifecycle(new_state)
        present = require_skill_lifecycle(
            current.metadata.get("skill_lifecycle", SkillLifecycle.CANDIDATE.value)
        )
        if target is SkillLifecycle.ACTIVE and present is not SkillLifecycle.VERIFIED:
            raise MemoryValidationError("test edilmemiş skill active olamaz")
        if target not in SKILL_TRANSITIONS[present]:
            raise MemoryValidationError("geçersiz skill geçişi")
        if target is SkillLifecycle.VERIFIED and not (evidence or current.metadata.get("test_evidence")):
            raise MemoryValidationError("verified için test kanıtı gerekir")
        metadata = dict(current.metadata)
        metadata["skill_lifecycle"] = target.value
        if evidence:
            metadata["test_evidence"] = evidence
        updated = MemoryRecord(
            memory_id=current.memory_id,
            category=current.category,
            title=current.title,
            content=current.content,
            tags=current.tags,
            source=current.source,
            confidence=current.confidence,
            created_at=current.created_at,
            updated_at=utc_now(),
            last_accessed_at=current.last_accessed_at,
            access_count=current.access_count,
            importance=current.importance,
            status=current.status,
            version=current.version + 1,
            metadata=metadata,
        )
        with self._connection:
            self._store_version(current)
            self._update_record(updated)
            self._upsert_fts(updated)
        return updated

    def record_experience_failure(
        self,
        *,
        title: str,
        error: str,
        tools_used: Iterable[str],
        cause: str,
        attempted_solution: str,
        outcome: str,
        lesson: str,
        source: str = "task",
    ) -> MemoryRecord:
        content = (
            f"Hata: {error}\nNeden: {cause}\nDenenen çözüm: {attempted_solution}\n"
            f"Sonuç: {outcome}\nÇıkarım: {lesson}"
        )
        return self.create_memory(
            category=MemoryCategory.EXPERIENCE,
            title=title,
            content=content,
            tags=("failure", "candidate"),
            source=source,
            confidence=0.6,
            importance=70,
            metadata={
                "outcome": "failure",
                "tools_used": list(tools_used),
                "cause": cause,
                "attempted_solution": attempted_solution,
                "lesson": lesson,
                "verified_skill": False,
                "verified_success": False,
                "experience_status": "candidate",
                "verification_pending": True,
            },
        )

    def record_experience_success(
        self,
        *,
        title: str,
        method: str,
        evidence: str,
        conditions: str,
        source: str = "task",
    ) -> MemoryRecord:
        content = f"Yöntem: {method}\nKanıt: {evidence}\nKoşullar: {conditions}"
        return self.create_memory(
            category=MemoryCategory.EXPERIENCE,
            title=title,
            content=content,
            tags=("success",),
            source=source,
            confidence=0.7,
            importance=60,
            metadata={
                "outcome": "success",
                "method": method,
                "evidence": evidence,
                "conditions": conditions,
                "verified_skill": False,
                "verified_success": False,
                "experience_status": "recorded",
            },
        )

    def export_memories(self, *args: Any, **kwargs: Any) -> dict[str, Any]:
        from maraton.memory.transfer import export_memories

        return export_memories(self, *args, **kwargs)

    def import_memories(self, *args: Any, **kwargs: Any) -> Any:
        from maraton.memory.transfer import import_memories

        return import_memories(self, *args, **kwargs)

    def _ensure_layout(self) -> None:
        for name in (
            "user",
            "machine",
            "experience",
            "task",
            "tool",
            "skill",
            "project",
            "index",
        ):
            (self.root / name).mkdir(parents=True, exist_ok=True)

    def _insert_record(self, record: MemoryRecord) -> None:
        self._connection.execute(
            """
            INSERT INTO memories (
                memory_id, category, title, content, tags_json, source, confidence,
                created_at, updated_at, last_accessed_at, access_count, importance,
                status, version, metadata_json
            ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
            """,
            self._record_params(record),
        )

    def _update_record(self, record: MemoryRecord) -> None:
        self._connection.execute(
            """
            UPDATE memories SET
                category = ?, title = ?, content = ?, tags_json = ?, source = ?,
                confidence = ?, created_at = ?, updated_at = ?, last_accessed_at = ?,
                access_count = ?, importance = ?, status = ?, version = ?, metadata_json = ?
            WHERE memory_id = ?
            """,
            (
                record.category.value,
                record.title,
                record.content,
                json.dumps(list(record.tags), ensure_ascii=True),
                record.source,
                record.confidence,
                record.created_at,
                record.updated_at,
                record.last_accessed_at,
                record.access_count,
                record.importance,
                record.status.value,
                record.version,
                json.dumps(record.metadata, ensure_ascii=True),
                record.memory_id,
            ),
        )

    def _store_version(self, record: MemoryRecord) -> None:
        self._connection.execute(
            """
            INSERT OR REPLACE INTO memory_versions(memory_id, version, snapshot_json, created_at)
            VALUES (?, ?, ?, ?)
            """,
            (
                record.memory_id,
                record.version,
                json.dumps(record.to_dict(), ensure_ascii=True, sort_keys=True),
                utc_now(),
            ),
        )

    def _upsert_fts(self, record: MemoryRecord) -> None:
        self._connection.execute(
            "DELETE FROM memories_fts WHERE memory_id = ?", (record.memory_id,)
        )
        if record.status is MemoryStatus.DELETED:
            return
        self._connection.execute(
            """
            INSERT INTO memories_fts(memory_id, category, title, content, tags)
            VALUES (?, ?, ?, ?, ?)
            """,
            (
                record.memory_id,
                record.category.value,
                record.title,
                record.content,
                " ".join(record.tags),
            ),
        )

    def _load(self, memory_id: str) -> MemoryRecord:
        row = self._connection.execute(
            "SELECT * FROM memories WHERE memory_id = ?", (memory_id,)
        ).fetchone()
        if row is None:
            raise MemoryNotFoundError(memory_id)
        return self._row_to_record(row)

    def _row_to_record(self, row: sqlite3.Row) -> MemoryRecord:
        return MemoryRecord(
            memory_id=row["memory_id"],
            category=require_category(row["category"]),
            title=row["title"],
            content=row["content"],
            tags=tuple(json.loads(row["tags_json"])),
            source=row["source"],
            confidence=float(row["confidence"]),
            created_at=row["created_at"],
            updated_at=row["updated_at"],
            last_accessed_at=row["last_accessed_at"],
            access_count=int(row["access_count"]),
            importance=int(row["importance"]),
            status=require_status(row["status"]),
            version=int(row["version"]),
            metadata=json.loads(row["metadata_json"]),
        )

    def _snapshot_to_record(self, payload: dict[str, Any]) -> MemoryRecord:
        return MemoryRecord(
            memory_id=payload["memory_id"],
            category=require_category(payload["category"]),
            title=payload["title"],
            content=payload["content"],
            tags=tuple(payload["tags"]),
            source=payload["source"],
            confidence=float(payload["confidence"]),
            created_at=payload["created_at"],
            updated_at=payload["updated_at"],
            last_accessed_at=payload["last_accessed_at"],
            access_count=int(payload["access_count"]),
            importance=int(payload["importance"]),
            status=require_status(payload["status"]),
            version=int(payload["version"]),
            metadata=dict(payload["metadata"]),
        )

    def _record_params(self, record: MemoryRecord) -> tuple[Any, ...]:
        return (
            record.memory_id,
            record.category.value,
            record.title,
            record.content,
            json.dumps(list(record.tags), ensure_ascii=True),
            record.source,
            record.confidence,
            record.created_at,
            record.updated_at,
            record.last_accessed_at,
            record.access_count,
            record.importance,
            record.status.value,
            record.version,
            json.dumps(record.metadata, ensure_ascii=True),
        )

    def integrity_ok(self) -> bool:
        check_integrity(self._connection)
        return True
