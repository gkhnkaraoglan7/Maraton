use crate::audit::VerificationAuditRecord;
use crate::error::VerificationError;
use crate::provenance::EvidenceProvenance;
use crate::types::{now_rfc3339, Evidence, EvidenceType, IntegrityStatus};
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::Value;
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

pub const EVIDENCE_SCHEMA_VERSION: i64 = 3;

pub(crate) struct GuiReceiptBinding {
    pub task_id: String,
    pub payload_sha256: String,
    pub screenshot_sha256: String,
    pub session_id_hash: String,
    pub collected_at: String,
}

pub struct EvidenceStore {
    pub db_path: PathBuf,
    connection: Connection,
    lock: Arc<Mutex<()>>,
}

fn store_lock(path: &Path) -> Arc<Mutex<()>> {
    static LOCKS: OnceLock<Mutex<HashMap<PathBuf, Arc<Mutex<()>>>>> = OnceLock::new();
    let mut locks = LOCKS
        .get_or_init(|| Mutex::new(HashMap::new()))
        .lock()
        .unwrap_or_else(|err| err.into_inner());
    locks
        .entry(path.to_path_buf())
        .or_insert_with(|| Arc::new(Mutex::new(())))
        .clone()
}

impl EvidenceStore {
    fn guard(&self) -> std::sync::MutexGuard<'_, ()> {
        self.lock.lock().unwrap_or_else(|err| err.into_inner())
    }

    pub fn open(root: &Path) -> Result<Self, VerificationError> {
        let index = root.join("evidence").join("index");
        fs::create_dir_all(&index).map_err(|err| VerificationError::Storage(err.to_string()))?;
        let db_path = index.join("maraton_evidence.sqlite3");
        let lock = store_lock(&db_path);
        let connection = {
            let _guard = lock.lock().unwrap_or_else(|err| err.into_inner());
            let mut connection = Connection::open(&db_path)
                .map_err(|err| VerificationError::Storage(err.to_string()))?;
            connection
                .busy_timeout(std::time::Duration::from_millis(10_000))
                .map_err(|err| VerificationError::Storage(err.to_string()))?;
            apply_migrations(&mut connection)?;
            connection
        };
        Ok(Self {
            db_path,
            connection,
            lock,
        })
    }

    pub(crate) fn insert_evidence(&mut self, evidence: &Evidence) -> Result<(), VerificationError> {
        let _guard = self.lock.lock().unwrap_or_else(|err| err.into_inner());
        let tx = self
            .connection
            .transaction()
            .map_err(|err| VerificationError::Storage(err.to_string()))?;
        let duplicate: Option<String> = tx
            .query_row(
                "SELECT evidence_id FROM evidence
                 WHERE task_id = ?1 AND evidence_type = ?2 AND content_hash = ?3 AND source = ?4",
                params![
                    evidence.task_id,
                    evidence.evidence_type.as_str(),
                    evidence.content_hash,
                    evidence.source
                ],
                |row| row.get(0),
            )
            .optional()
            .map_err(|err| VerificationError::Storage(err.to_string()))?;
        if duplicate.is_some() {
            return Err(VerificationError::Rejected(
                "mükerrer kanıt kaydı reddedildi".into(),
            ));
        }
        tx.execute(
            "INSERT INTO evidence (
                evidence_id, task_id, evidence_type, source, collected_at, content, content_ref,
                content_hash, metadata_json, collector_id, integrity_status, provenance
            ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
            params![
                evidence.evidence_id,
                evidence.task_id,
                evidence.evidence_type.as_str(),
                evidence.source,
                evidence.collected_at,
                evidence.content,
                evidence.content_ref,
                evidence.content_hash,
                evidence.metadata.to_string(),
                evidence.collector_id,
                evidence.integrity_status.as_str(),
                evidence.provenance.as_str()
            ],
        )
        .map_err(|err| VerificationError::Storage(err.to_string()))?;
        tx.commit()
            .map_err(|err| VerificationError::Storage(err.to_string()))?;
        Ok(())
    }

    pub fn get_evidence(&self, evidence_id: &str) -> Result<Evidence, VerificationError> {
        let _guard = self.guard();
        self.connection
            .query_row(
                "SELECT evidence_id, task_id, evidence_type, source, collected_at, content, content_ref,
                        content_hash, metadata_json, collector_id, integrity_status, provenance
                 FROM evidence WHERE evidence_id = ?1",
                params![evidence_id],
                row_to_evidence,
            )
            .optional()
            .map_err(|err| VerificationError::Storage(err.to_string()))?
            .ok_or_else(|| VerificationError::Invalid(format!("kanıt bulunamadı: {evidence_id}")))
    }

    pub fn list_task_evidence(&self, task_id: &str) -> Result<Vec<Evidence>, VerificationError> {
        let _guard = self.guard();
        let mut statement = self
            .connection
            .prepare(
                "SELECT evidence_id, task_id, evidence_type, source, collected_at, content, content_ref,
                        content_hash, metadata_json, collector_id, integrity_status, provenance
                 FROM evidence WHERE task_id = ?1 ORDER BY collected_at ASC",
            )
            .map_err(|err| VerificationError::Storage(err.to_string()))?;
        let rows = statement
            .query_map(params![task_id], row_to_evidence)
            .map_err(|err| VerificationError::Storage(err.to_string()))?;
        let mut items = Vec::new();
        for row in rows {
            items.push(row.map_err(|err| VerificationError::Storage(err.to_string()))?);
        }
        Ok(items)
    }

    pub(crate) fn write_audit(
        &mut self,
        record: &VerificationAuditRecord,
    ) -> Result<(), VerificationError> {
        let _guard = self.lock.lock().unwrap_or_else(|err| err.into_inner());
        self.connection
            .execute(
                "INSERT INTO verification_audit(timestamp, task_id, event, detail) VALUES (?1, ?2, ?3, ?4)",
                params![record.timestamp, record.task_id, record.event, record.detail],
            )
            .map_err(|err| VerificationError::Storage(err.to_string()))?;
        Ok(())
    }

    pub(crate) fn insert_gui_receipt(
        &mut self,
        observation_id: &str,
        task_id: &str,
        payload_sha256: &str,
        screenshot_sha256: &str,
        session_id_hash: &str,
        collected_at: &str,
    ) -> Result<(), VerificationError> {
        let _guard = self.lock.lock().unwrap_or_else(|err| err.into_inner());
        self.connection
            .execute(
                "INSERT INTO gui_observation_receipt (
                    observation_id, task_id, payload_sha256, screenshot_sha256,
                    session_id_hash, collected_at
                ) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                params![
                    observation_id,
                    task_id,
                    payload_sha256,
                    screenshot_sha256,
                    session_id_hash,
                    collected_at
                ],
            )
            .map_err(|err| VerificationError::Storage(err.to_string()))?;
        Ok(())
    }

    pub(crate) fn rollback_gui_observation(
        &mut self,
        task_id: &str,
        observation_id: &str,
        evidence_id: &str,
    ) -> Result<(), VerificationError> {
        let _guard = self.lock.lock().unwrap_or_else(|err| err.into_inner());
        let tx = self
            .connection
            .transaction()
            .map_err(|err| VerificationError::Storage(err.to_string()))?;
        tx.execute(
            "DELETE FROM evidence WHERE evidence_id = ?1 AND task_id = ?2",
            params![evidence_id, task_id],
        )
        .map_err(|err| VerificationError::Storage(err.to_string()))?;
        tx.execute(
            "DELETE FROM gui_observation_receipt WHERE observation_id = ?1 AND task_id = ?2",
            params![observation_id, task_id],
        )
        .map_err(|err| VerificationError::Storage(err.to_string()))?;
        tx.commit()
            .map_err(|err| VerificationError::Storage(err.to_string()))?;
        Ok(())
    }

    pub(crate) fn list_gui_receipt_ids(&self) -> Result<Vec<String>, VerificationError> {
        let _guard = self.guard();
        let mut statement = self
            .connection
            .prepare("SELECT observation_id FROM gui_observation_receipt ORDER BY observation_id")
            .map_err(|err| VerificationError::Storage(err.to_string()))?;
        let rows = statement
            .query_map([], |row| row.get::<_, String>(0))
            .map_err(|err| VerificationError::Storage(err.to_string()))?;
        let mut ids = Vec::new();
        for row in rows {
            ids.push(row.map_err(|err| VerificationError::Storage(err.to_string()))?);
        }
        Ok(ids)
    }

    pub(crate) fn list_gui_screenshot_refs(&self) -> Result<Vec<String>, VerificationError> {
        let _guard = self.guard();
        let mut statement = self
            .connection
            .prepare(
                "SELECT content_ref FROM evidence
                 WHERE evidence_type = 'gui_state' AND content_ref IS NOT NULL",
            )
            .map_err(|err| VerificationError::Storage(err.to_string()))?;
        let rows = statement
            .query_map([], |row| row.get::<_, String>(0))
            .map_err(|err| VerificationError::Storage(err.to_string()))?;
        let mut refs = Vec::new();
        for row in rows {
            refs.push(row.map_err(|err| VerificationError::Storage(err.to_string()))?);
        }
        Ok(refs)
    }

    pub(crate) fn gui_receipt(
        &self,
        observation_id: &str,
    ) -> Result<Option<GuiReceiptBinding>, VerificationError> {
        let _guard = self.guard();
        self.connection
            .query_row(
                "SELECT task_id, payload_sha256, screenshot_sha256, session_id_hash, collected_at
                 FROM gui_observation_receipt WHERE observation_id = ?1",
                params![observation_id],
                |row| {
                    Ok(GuiReceiptBinding {
                        task_id: row.get(0)?,
                        payload_sha256: row.get(1)?,
                        screenshot_sha256: row.get(2)?,
                        session_id_hash: row.get(3)?,
                        collected_at: row.get(4)?,
                    })
                },
            )
            .optional()
            .map_err(|err| VerificationError::Storage(err.to_string()))
    }

    pub fn audit_records(&self) -> Result<Vec<VerificationAuditRecord>, VerificationError> {
        let _guard = self.guard();
        let mut statement = self
            .connection
            .prepare(
                "SELECT timestamp, task_id, event, detail FROM verification_audit ORDER BY timestamp ASC",
            )
            .map_err(|err| VerificationError::Storage(err.to_string()))?;
        let rows = statement
            .query_map([], |row| {
                Ok(VerificationAuditRecord {
                    timestamp: row.get(0)?,
                    task_id: row.get(1)?,
                    event: row.get(2)?,
                    detail: row.get(3)?,
                })
            })
            .map_err(|err| VerificationError::Storage(err.to_string()))?;
        let mut items = Vec::new();
        for row in rows {
            items.push(row.map_err(|err| VerificationError::Storage(err.to_string()))?);
        }
        Ok(items)
    }
}

fn apply_migrations(connection: &mut Connection) -> Result<(), VerificationError> {
    connection
        .execute_batch(
            "PRAGMA foreign_keys = ON; PRAGMA journal_mode = WAL; PRAGMA busy_timeout = 5000;",
        )
        .map_err(|err| VerificationError::Storage(err.to_string()))?;
    let tx = connection
        .transaction()
        .map_err(|err| VerificationError::Storage(err.to_string()))?;
    tx.execute(
        "CREATE TABLE IF NOT EXISTS schema_migrations (
                version INTEGER PRIMARY KEY,
                applied_at TEXT NOT NULL
            )",
        [],
    )
    .map_err(|err| VerificationError::Storage(err.to_string()))?;
    let current: i64 = tx
        .query_row("SELECT MAX(version) FROM schema_migrations", [], |row| {
            row.get::<_, Option<i64>>(0)
        })
        .map_err(|err| VerificationError::Storage(err.to_string()))?
        .unwrap_or(0);
    if current < 1 {
        tx.execute_batch(
            r#"
                CREATE TABLE evidence (
                    evidence_id TEXT PRIMARY KEY,
                    task_id TEXT NOT NULL,
                    evidence_type TEXT NOT NULL,
                    source TEXT NOT NULL,
                    collected_at TEXT NOT NULL,
                    content TEXT,
                    content_ref TEXT,
                    content_hash TEXT NOT NULL,
                    metadata_json TEXT NOT NULL,
                    collector_id TEXT NOT NULL,
                    integrity_status TEXT NOT NULL
                );
                CREATE UNIQUE INDEX idx_evidence_dedup
                    ON evidence(task_id, evidence_type, content_hash, source);
                CREATE INDEX idx_evidence_task ON evidence(task_id);
                CREATE TABLE verification_audit (
                    id INTEGER PRIMARY KEY AUTOINCREMENT,
                    timestamp TEXT NOT NULL,
                    task_id TEXT NOT NULL,
                    event TEXT NOT NULL,
                    detail TEXT NOT NULL
                );
                "#,
        )
        .map_err(|err| VerificationError::Storage(err.to_string()))?;
        tx.execute(
            "INSERT INTO schema_migrations(version, applied_at) VALUES (?1, ?2)",
            params![1, now_rfc3339()],
        )
        .map_err(|err| VerificationError::Storage(err.to_string()))?;
    }
    if current < 2 {
        tx.execute_batch(
            "ALTER TABLE evidence ADD COLUMN provenance TEXT NOT NULL DEFAULT 'untrusted';",
        )
        .map_err(|err| VerificationError::Storage(err.to_string()))?;
        tx.execute(
            "INSERT INTO schema_migrations(version, applied_at) VALUES (?1, ?2)",
            params![2, now_rfc3339()],
        )
        .map_err(|err| VerificationError::Storage(err.to_string()))?;
    }
    if current < 3 {
        tx.execute_batch(
            r#"
                CREATE TABLE IF NOT EXISTS gui_observation_receipt (
                    observation_id TEXT PRIMARY KEY,
                    task_id TEXT NOT NULL,
                    payload_sha256 TEXT NOT NULL,
                    screenshot_sha256 TEXT NOT NULL,
                    session_id_hash TEXT NOT NULL,
                    collected_at TEXT NOT NULL
                );
                CREATE INDEX IF NOT EXISTS idx_gui_receipt_task
                    ON gui_observation_receipt(task_id);
                "#,
        )
        .map_err(|err| VerificationError::Storage(err.to_string()))?;
        tx.execute(
            "INSERT INTO schema_migrations(version, applied_at) VALUES (?1, ?2)",
            params![3, now_rfc3339()],
        )
        .map_err(|err| VerificationError::Storage(err.to_string()))?;
    }
    tx.commit()
        .map_err(|err| VerificationError::Storage(err.to_string()))?;
    Ok(())
}

fn row_to_evidence(row: &rusqlite::Row<'_>) -> rusqlite::Result<Evidence> {
    let evidence_type = EvidenceType::parse(&row.get::<_, String>(2)?).ok_or_else(|| {
        rusqlite::Error::FromSqlConversionFailure(
            2,
            rusqlite::types::Type::Text,
            "bilinmeyen kanıt türü".into(),
        )
    })?;
    let metadata: Value = serde_json::from_str(&row.get::<_, String>(8)?).map_err(|err| {
        rusqlite::Error::FromSqlConversionFailure(8, rusqlite::types::Type::Text, err.into())
    })?;
    Ok(Evidence {
        evidence_id: row.get(0)?,
        task_id: row.get(1)?,
        evidence_type,
        source: row.get(3)?,
        collected_at: row.get(4)?,
        content: row.get(5)?,
        content_ref: row.get(6)?,
        content_hash: row.get(7)?,
        metadata,
        collector_id: row.get(9)?,
        integrity_status: IntegrityStatus::parse(&row.get::<_, String>(10)?),
        // SQLite provenance metni güvenilir enum'a çevrilmez. Köken collector yeniden doğrulamasıyla kurulur.
        provenance: {
            let _claimed = EvidenceProvenance::claimed_label(&row.get::<_, String>(11)?);
            EvidenceProvenance::Untrusted
        },
    })
}
