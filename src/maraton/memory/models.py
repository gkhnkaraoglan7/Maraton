"""Bellek kayıt modelleri."""

from __future__ import annotations

from dataclasses import dataclass, field
from enum import Enum
from typing import Any


class MemoryCategory(Enum):
    USER = "user"
    MACHINE = "machine"
    EXPERIENCE = "experience"
    TASK = "task"
    TOOL = "tool"
    SKILL = "skill"
    PROJECT = "project"

    @classmethod
    def parse(cls, value: object) -> MemoryCategory | None:
        if isinstance(value, cls):
            return value
        if not isinstance(value, str):
            return None
        try:
            return cls(value)
        except ValueError:
            return None


class MemoryStatus(Enum):
    ACTIVE = "active"
    ARCHIVED = "archived"
    DELETED = "deleted"

    @classmethod
    def parse(cls, value: object) -> MemoryStatus | None:
        if isinstance(value, cls):
            return value
        if not isinstance(value, str):
            return None
        try:
            return cls(value)
        except ValueError:
            return None


class SkillLifecycle(Enum):
    CANDIDATE = "candidate"
    TESTING = "testing"
    VERIFIED = "verified"
    ACTIVE = "active"
    DEPRECATED = "deprecated"

    @classmethod
    def parse(cls, value: object) -> SkillLifecycle | None:
        if isinstance(value, cls):
            return value
        if not isinstance(value, str):
            return None
        try:
            return cls(value)
        except ValueError:
            return None


PORTABLE_CATEGORIES = frozenset(
    {
        MemoryCategory.USER,
        MemoryCategory.EXPERIENCE,
        MemoryCategory.TASK,
        MemoryCategory.TOOL,
        MemoryCategory.SKILL,
        MemoryCategory.PROJECT,
    }
)
MACHINE_LOCAL_CATEGORIES = frozenset({MemoryCategory.MACHINE})
EXPORT_SCHEMA_VERSION = "maraton-memory-export-v1"
IMPORTANCE_MIN = 0
IMPORTANCE_MAX = 100


@dataclass(frozen=True)
class MemoryRecord:
    memory_id: str
    category: MemoryCategory
    title: str
    content: str
    tags: tuple[str, ...]
    source: str
    confidence: float
    created_at: str
    updated_at: str
    last_accessed_at: str
    access_count: int
    importance: int
    status: MemoryStatus
    version: int
    metadata: dict[str, Any] = field(default_factory=dict)

    def to_dict(self) -> dict[str, Any]:
        return {
            "memory_id": self.memory_id,
            "category": self.category.value,
            "title": self.title,
            "content": self.content,
            "tags": list(self.tags),
            "source": self.source,
            "confidence": self.confidence,
            "created_at": self.created_at,
            "updated_at": self.updated_at,
            "last_accessed_at": self.last_accessed_at,
            "access_count": self.access_count,
            "importance": self.importance,
            "status": self.status.value,
            "version": self.version,
            "metadata": dict(self.metadata),
        }


@dataclass(frozen=True)
class SearchHit:
    memory_id: str
    category: str
    title: str
    summary: str
    tags: tuple[str, ...]
    status: str
    importance: int
    confidence: float
    updated_at: str
    last_accessed_at: str
    match: str


@dataclass(frozen=True)
class ImportReport:
    dry_run: bool
    imported: tuple[str, ...]
    conflicts: tuple[str, ...]
    rejected: tuple[str, ...]
    message: str
