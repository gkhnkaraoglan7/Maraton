"""SQLite şema ve migration."""

from __future__ import annotations

import sqlite3

from maraton.memory.errors import MemoryStorageError
from maraton.memory.validation import utc_now

SCHEMA_VERSION = 1


def ensure_fts5(connection: sqlite3.Connection) -> None:
    try:
        connection.execute("CREATE VIRTUAL TABLE IF NOT EXISTS _fts5_probe USING fts5(x)")
        connection.execute("DROP TABLE IF EXISTS _fts5_probe")
    except sqlite3.Error as exc:
        raise MemoryStorageError("SQLite FTS5 bu derlemede yok") from exc


def apply_migrations(connection: sqlite3.Connection) -> None:
    connection.execute("PRAGMA foreign_keys = ON")
    connection.execute("PRAGMA journal_mode = WAL")
    ensure_fts5(connection)
    connection.execute(
        """
        CREATE TABLE IF NOT EXISTS schema_migrations (
            version INTEGER PRIMARY KEY,
            applied_at TEXT NOT NULL
        )
        """
    )
    row = connection.execute(
        "SELECT MAX(version) FROM schema_migrations"
    ).fetchone()
    current = int(row[0]) if row and row[0] is not None else 0
    if current < 1:
        _migrate_v1(connection)
        connection.execute(
            "INSERT INTO schema_migrations(version, applied_at) VALUES (?, ?)",
            (1, utc_now()),
        )
    check_integrity(connection)


def check_integrity(connection: sqlite3.Connection) -> None:
    result = connection.execute("PRAGMA integrity_check").fetchone()
    if not result or result[0] != "ok":
        raise MemoryStorageError("veritabanı bütünlük kontrolü başarısız")


def _migrate_v1(connection: sqlite3.Connection) -> None:
    connection.executescript(
        """
        CREATE TABLE memories (
            memory_id TEXT PRIMARY KEY,
            category TEXT NOT NULL CHECK(category IN (
                'user','machine','experience','task','tool','skill','project'
            )),
            title TEXT NOT NULL,
            content TEXT NOT NULL,
            tags_json TEXT NOT NULL,
            source TEXT NOT NULL,
            confidence REAL NOT NULL CHECK(confidence >= 0.0 AND confidence <= 1.0),
            created_at TEXT NOT NULL,
            updated_at TEXT NOT NULL,
            last_accessed_at TEXT NOT NULL,
            access_count INTEGER NOT NULL DEFAULT 0,
            importance INTEGER NOT NULL CHECK(importance >= 0 AND importance <= 100),
            status TEXT NOT NULL CHECK(status IN ('active','archived','deleted')),
            version INTEGER NOT NULL,
            metadata_json TEXT NOT NULL
        );

        CREATE TABLE memory_versions (
            memory_id TEXT NOT NULL,
            version INTEGER NOT NULL,
            snapshot_json TEXT NOT NULL,
            created_at TEXT NOT NULL,
            PRIMARY KEY (memory_id, version),
            FOREIGN KEY (memory_id) REFERENCES memories(memory_id)
        );

        CREATE INDEX idx_memories_category ON memories(category);
        CREATE INDEX idx_memories_status ON memories(status);
        CREATE INDEX idx_memories_importance ON memories(importance);
        CREATE INDEX idx_memories_updated ON memories(updated_at);
        CREATE INDEX idx_memories_accessed ON memories(last_accessed_at);

        CREATE VIRTUAL TABLE memories_fts USING fts5(
            memory_id UNINDEXED,
            category UNINDEXED,
            title,
            content,
            tags
        );
        """
    )
