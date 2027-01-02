"""Taşınabilir bellek dışa/içe aktarma. Otomatik senkronizasyon yoktur."""

from __future__ import annotations

import hashlib
import json
from pathlib import Path
from typing import Any, Iterable

from maraton.memory.errors import MemoryTransferError, MemoryValidationError
from maraton.memory.models import (
    EXPORT_SCHEMA_VERSION,
    MACHINE_LOCAL_CATEGORIES,
    PORTABLE_CATEGORIES,
    ImportReport,
    MemoryCategory,
    MemoryRecord,
    MemoryStatus,
)
from maraton.memory.validation import (
    MAX_CONTENT,
    MAX_JSON_BYTES,
    MAX_TITLE,
    reject_confirmed_secrets,
    require_category,
    require_confidence,
    require_importance,
    require_memory_id,
    require_metadata,
    require_status,
    require_tags,
    require_text,
    resolve_under_root,
    utc_now,
)


def _canonical(payload: dict[str, Any]) -> str:
    return json.dumps(payload, ensure_ascii=True, sort_keys=True, separators=(",", ":"))


def _digest(payload: dict[str, Any]) -> str:
    return hashlib.sha256(_canonical(payload).encode("utf-8")).hexdigest()


def export_memories(
    engine: Any,
    path: str | Path,
    *,
    categories: Iterable[str] | None = None,
    allowed_root: str | Path | None = None,
) -> dict[str, Any]:
    root = Path(allowed_root) if allowed_root is not None else engine.root
    target = resolve_under_root(path, root)
    selected_input = None if categories is None else list(categories)
    if not selected_input:
        selected = sorted(item.value for item in PORTABLE_CATEGORIES)
    else:
        selected = []
        for item in selected_input:
            category = require_category(item)
            selected.append(category.value)
    records: list[dict[str, Any]] = []
    for category in selected:
        for record in engine.list_memories(
            category=category, status=None, limit=100, offset=0
        ):
            if record.status is MemoryStatus.DELETED:
                continue
            records.append(record.to_dict())
        # pagination if more than 100
        offset = 100
        while True:
            batch = engine.list_memories(
                category=category, status=None, limit=100, offset=offset
            )
            if not batch:
                break
            for record in batch:
                if record.status is MemoryStatus.DELETED:
                    continue
                records.append(record.to_dict())
            offset += 100
    body = {
        "schema_version": EXPORT_SCHEMA_VERSION,
        "exported_at": utc_now(),
        "categories": selected,
        "records": records,
    }
    manifest = {
        "sha256": _digest(body),
        "record_count": len(records),
    }
    document = dict(body)
    document["manifest"] = manifest
    encoded = json.dumps(document, ensure_ascii=True, indent=2)
    if len(encoded.encode("utf-8")) > MAX_JSON_BYTES:
        raise MemoryTransferError("dışa aktarma çok büyük")
    _reject_unimported_overwrite(target, records)
    target.write_text(encoded, encoding="utf-8")
    return document


def _reject_unimported_overwrite(target: Path, new_records: list[dict[str, Any]]) -> None:
    if not target.is_file():
        return
    try:
        existing = json.loads(target.read_text(encoding="utf-8"))
    except (OSError, json.JSONDecodeError):
        return
    if not isinstance(existing, dict) or existing.get("schema_version") != EXPORT_SCHEMA_VERSION:
        return
    existing_records = existing.get("records")
    if not isinstance(existing_records, list):
        return
    new_ids = {
        str(item.get("memory_id"))
        for item in new_records
        if isinstance(item, dict) and item.get("memory_id")
    }
    for item in existing_records:
        if isinstance(item, dict) and item.get("memory_id") and str(item.get("memory_id")) not in new_ids:
            raise MemoryTransferError("dışa aktarma içe aktarılmamış kayıtların üzerine yazmaz")


def import_memories(
    engine: Any,
    path: str | Path,
    *,
    dry_run: bool = False,
    allowed_root: str | Path | None = None,
) -> ImportReport:
    root = Path(allowed_root) if allowed_root is not None else engine.root
    source = resolve_under_root(path, root)
    try:
        raw = source.read_text(encoding="utf-8")
    except OSError as exc:
        raise MemoryTransferError("içe aktarma dosyası okunamadı") from exc
    if len(raw.encode("utf-8")) > MAX_JSON_BYTES:
        raise MemoryTransferError("içe aktarma dosyası çok büyük")
    try:
        document = json.loads(raw)
    except json.JSONDecodeError as exc:
        raise MemoryTransferError("bozuk JSON") from exc
    if not isinstance(document, dict):
        raise MemoryTransferError("içe aktarma şeması geçersiz")
    if document.get("schema_version") != EXPORT_SCHEMA_VERSION:
        raise MemoryTransferError("şema sürümü geçersiz")
    manifest = document.get("manifest")
    records = document.get("records")
    if not isinstance(manifest, dict) or not isinstance(records, list):
        raise MemoryTransferError("manifest veya kayıtlar eksik")
    body = {
        "schema_version": document.get("schema_version"),
        "exported_at": document.get("exported_at"),
        "categories": document.get("categories"),
        "records": records,
    }
    if manifest.get("sha256") != _digest(body):
        raise MemoryTransferError("SHA-256 uyuşmuyor")
    imported: list[str] = []
    conflicts: list[str] = []
    rejected: list[str] = []
    prepared: list[MemoryRecord] = []
    for item in records:
        try:
            record = _record_from_export(item)
        except (MemoryValidationError, KeyError, TypeError, ValueError):
            rejected.append(str(item.get("memory_id", "?")) if isinstance(item, dict) else "?")
            continue
        existing = engine._connection.execute(
            "SELECT memory_id FROM memories WHERE memory_id = ?",
            (record.memory_id,),
        ).fetchone()
        if existing is not None:
            conflicts.append(record.memory_id)
            continue
        prepared.append(record)
        imported.append(record.memory_id)
    if rejected:
        return ImportReport(
            dry_run=dry_run,
            imported=(),
            conflicts=tuple(conflicts),
            rejected=tuple(rejected),
            message="bozuk kayıtlar reddedildi",
        )
    if dry_run:
        return ImportReport(
            dry_run=True,
            imported=tuple(imported),
            conflicts=tuple(conflicts),
            rejected=(),
            message="kayıt yazılmadı; sonraki görev dry_run=false yazabilir",
        )
    try:
        with engine._connection:
            for record in prepared:
                engine._insert_record(record)
                engine._store_version(record)
                engine._upsert_fts(record)
    except Exception as exc:
        raise MemoryTransferError("içe aktarma geri alındı") from exc
    return ImportReport(
        dry_run=False,
        imported=tuple(imported),
        conflicts=tuple(conflicts),
        rejected=(),
        message="içe aktarma tamamlandı",
    )


def _record_from_export(item: object) -> MemoryRecord:
    if not isinstance(item, dict):
        raise MemoryValidationError("kayıt nesne değil")
    category = require_category(item.get("category"))
    metadata = require_metadata(item.get("metadata") or {})
    title = require_text(item["title"], field="title", max_len=MAX_TITLE)
    content = require_text(item["content"], field="content", max_len=MAX_CONTENT)
    reject_confirmed_secrets(title, content, json.dumps(metadata, ensure_ascii=True))
    return MemoryRecord(
        memory_id=require_memory_id(item["memory_id"]),
        category=category,
        title=title,
        content=content,
        tags=require_tags(item.get("tags") or ()),
        source=require_text(item.get("source", "import"), field="source", max_len=120),
        confidence=require_confidence(item["confidence"]),
        created_at=require_text(item["created_at"], field="created_at", max_len=64),
        updated_at=require_text(item["updated_at"], field="updated_at", max_len=64),
        last_accessed_at=require_text(
            item.get("last_accessed_at", item["updated_at"]),
            field="last_accessed_at",
            max_len=64,
        ),
        access_count=int(item.get("access_count", 0)),
        importance=require_importance(item["importance"]),
        status=require_status(item.get("status", MemoryStatus.ACTIVE.value)),
        version=int(item.get("version", 1)),
        metadata=metadata,
    )
