"""Bellek girdi doğrulama ve yol güvenliği."""

from __future__ import annotations

import json
import re
from datetime import datetime, timezone
from pathlib import Path
from typing import Any

from maraton.memory.errors import MemoryValidationError
from maraton.memory.models import (
    IMPORTANCE_MAX,
    IMPORTANCE_MIN,
    MemoryCategory,
    MemoryStatus,
    SkillLifecycle,
)

MEMORY_ID_RE = re.compile(r"^[A-Za-z0-9._:-]{1,128}$")
MAX_TITLE = 200
MAX_CONTENT = 256_000
MAX_METADATA_BYTES = 32_000
MAX_TAG = 64
MAX_TAGS = 32
MAX_JSON_BYTES = 5_000_000

CLEAR_SECRET_RE = re.compile(
    r"(?i)\b(api[_-]?key|secret|password|passwd|token)\b\s*[:=]\s*\S+"
)
BEARER_RE = re.compile(r"(?i)\bbearer\s+[A-Za-z0-9\-._~+/]+=*")
UNCERTAIN_SECRET_RE = re.compile(
    r"(?i)\b(api[_-]?key|secret|password|passwd|token|credential)\b"
)


def utc_now() -> str:
    return datetime.now(timezone.utc).replace(microsecond=0).isoformat()


def require_category(value: object) -> MemoryCategory:
    category = MemoryCategory.parse(value)
    if category is None:
        raise MemoryValidationError("geçersiz kategori")
    return category


def require_status(value: object) -> MemoryStatus:
    status = MemoryStatus.parse(value)
    if status is None:
        raise MemoryValidationError("geçersiz status")
    return status


def require_memory_id(value: object) -> str:
    if not isinstance(value, str) or not MEMORY_ID_RE.fullmatch(value):
        raise MemoryValidationError("geçersiz memory_id")
    return value


def require_text(value: object, *, field: str, max_len: int, allow_empty: bool = False) -> str:
    if not isinstance(value, str):
        raise MemoryValidationError(f"{field} string olmalıdır")
    text = value.strip() if field != "content" else value
    if not allow_empty and not str(text).strip():
        raise MemoryValidationError(f"{field} boş olamaz")
    if len(value) > max_len:
        raise MemoryValidationError(f"{field} çok uzun")
    return value if field == "content" else text


def require_tags(value: object) -> tuple[str, ...]:
    if value is None:
        return ()
    if not isinstance(value, (list, tuple)):
        raise MemoryValidationError("tags liste olmalıdır")
    if len(value) > MAX_TAGS:
        raise MemoryValidationError("çok fazla etiket")
    tags: list[str] = []
    for item in value:
        if not isinstance(item, str) or not item.strip() or len(item) > MAX_TAG:
            raise MemoryValidationError("geçersiz etiket")
        tags.append(item.strip())
    return tuple(tags)


def require_confidence(value: object) -> float:
    if isinstance(value, bool) or not isinstance(value, (int, float)):
        raise MemoryValidationError("geçersiz confidence")
    number = float(value)
    if number < 0.0 or number > 1.0:
        raise MemoryValidationError("geçersiz confidence")
    return number


def require_importance(value: object) -> int:
    if isinstance(value, bool) or not isinstance(value, int):
        raise MemoryValidationError("geçersiz importance")
    if value < IMPORTANCE_MIN or value > IMPORTANCE_MAX:
        raise MemoryValidationError("geçersiz importance")
    return value


def require_metadata(value: object) -> dict[str, Any]:
    if value is None:
        return {}
    if not isinstance(value, dict):
        raise MemoryValidationError("metadata nesne olmalıdır")
    try:
        encoded = json.dumps(value, ensure_ascii=True)
    except (TypeError, ValueError) as exc:
        raise MemoryValidationError("geçersiz metadata") from exc
    if len(encoded.encode("utf-8")) > MAX_METADATA_BYTES:
        raise MemoryValidationError("metadata çok büyük")
    return dict(value)


def inspect_secrets(*parts: str) -> str | None:
    blob = "\n".join(parts)
    if CLEAR_SECRET_RE.search(blob) or BEARER_RE.search(blob):
        return "confirmed"
    if UNCERTAIN_SECRET_RE.search(blob):
        return "uncertain"
    return None


def reject_confirmed_secrets(*parts: str) -> str | None:
    finding = inspect_secrets(*parts)
    if finding == "confirmed":
        raise MemoryValidationError("olası sır otomatik kaydedilemez")
    return finding


def fts_query(text: str) -> str | None:
    tokens = re.findall(r"\w+", text, flags=re.UNICODE)
    if not tokens:
        return None
    return " ".join(f'"{token}"' for token in tokens)


def resolve_under_root(path: str | Path, root: str | Path) -> Path:
    raw = Path(path)
    if any(part == ".." for part in raw.parts):
        raise MemoryValidationError("path traversal reddedildi")
    resolved = raw.expanduser().resolve()
    allowed = Path(root).expanduser().resolve()
    if resolved != allowed and allowed not in resolved.parents:
        raise MemoryValidationError("yol izin verilen kökün dışında")
    return resolved


def require_skill_lifecycle(value: object) -> SkillLifecycle:
    lifecycle = SkillLifecycle.parse(value)
    if lifecycle is None:
        raise MemoryValidationError("geçersiz skill yaşam döngüsü")
    return lifecycle
