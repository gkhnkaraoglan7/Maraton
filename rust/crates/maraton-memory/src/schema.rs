use crate::errors::MemoryError;
use crate::validation::utc_now;
use rusqlite::Connection;

pub const SCHEMA_VERSION: i64 = 1;

pub fn ensure_fts5(connection: &Connection) -> Result<(), MemoryError> {
    connection
        .execute_batch(
            "CREATE VIRTUAL TABLE IF NOT EXISTS _fts5_probe USING fts5(x);
             DROP TABLE IF EXISTS _fts5_probe;",
        )
        .map_err(|_| MemoryError::storage("SQLite FTS5 bu derlemede yok"))
}

pub fn apply_migrations(connection: &Connection) -> Result<(), MemoryError> {
    connection
        .execute_batch("PRAGMA foreign_keys = ON; PRAGMA journal_mode = WAL;")
        .map_err(|err| MemoryError::storage(err.to_string()))?;
    ensure_fts5(connection)?;
    connection
        .execute(
            "CREATE TABLE IF NOT EXISTS schema_migrations (
                version INTEGER PRIMARY KEY,
                applied_at TEXT NOT NULL
            )",
            [],
        )
        .map_err(|err| MemoryError::storage(err.to_string()))?;
    let current: i64 = connection
        .query_row("SELECT MAX(version) FROM schema_migrations", [], |row| {
            row.get::<_, Option<i64>>(0)
        })
        .map_err(|err| MemoryError::storage(err.to_string()))?
        .unwrap_or(0);
    if current < 1 {
        migrate_v1(connection)?;
        connection
            .execute(
                "INSERT INTO schema_migrations(version, applied_at) VALUES (?1, ?2)",
                rusqlite::params![1, utc_now()],
            )
            .map_err(|err| MemoryError::storage(err.to_string()))?;
    }
    check_integrity(connection)
}

pub fn check_integrity(connection: &Connection) -> Result<(), MemoryError> {
    let result: String = connection
        .query_row("PRAGMA integrity_check", [], |row| row.get(0))
        .map_err(|err| MemoryError::storage(err.to_string()))?;
    if result != "ok" {
        return Err(MemoryError::storage(
            "veritabanı bütünlük kontrolü başarısız",
        ));
    }
    Ok(())
}

fn migrate_v1(connection: &Connection) -> Result<(), MemoryError> {
    connection
        .execute_batch(
            r#"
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
            "#,
        )
        .map_err(|err| MemoryError::storage(err.to_string()))
}
