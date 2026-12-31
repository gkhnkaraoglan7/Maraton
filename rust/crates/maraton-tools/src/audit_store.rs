use crate::execution::{ExecutionResult, ExecutionStatus};
use chrono::{SecondsFormat, Utc};
use rusqlite::{params, Connection, OptionalExtension};
use std::fs;
use std::path::{Path, PathBuf};
use thiserror::Error;

pub const EXECUTION_SCHEMA_VERSION: i64 = 1;

#[derive(Debug, Error, Clone, PartialEq, Eq)]
#[error("{0}")]
pub struct ExecutionAuditError(pub String);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExecutionAuditRecord {
    pub execution_id: String,
    pub task_id: String,
    pub tool_id: String,
    pub timestamp: String,
    pub decision: String,
    pub risk_level: String,
    pub approval_required: bool,
    pub approval_result: String,
    pub execution_status: String,
    pub execution_performed: bool,
    pub duration_ms: u64,
    pub error_category: String,
    pub idempotency_result: String,
    pub reason: String,
}

pub trait ExecutionAuditStore {
    fn write_record(&mut self, record: &ExecutionAuditRecord) -> Result<(), ExecutionAuditError>;
    fn records(&self) -> Result<Vec<ExecutionAuditRecord>, ExecutionAuditError>;
    fn lookup_idempotency(
        &self,
        key: &str,
    ) -> Result<Option<StoredIdempotency>, ExecutionAuditError>;
    fn store_idempotency(&mut self, record: &StoredIdempotency) -> Result<(), ExecutionAuditError>;
}

#[derive(Debug, Clone)]
pub struct StoredIdempotency {
    pub key: String,
    pub execution_id: String,
    pub task_id: String,
    pub tool_id: String,
    pub status: ExecutionStatus,
    pub result_json: String,
    pub uncertain: bool,
    pub side_effect_applied: bool,
}

pub struct SqliteExecutionAuditStore {
    pub db_path: PathBuf,
    connection: Connection,
}

impl SqliteExecutionAuditStore {
    pub fn open(root: &Path) -> Result<Self, ExecutionAuditError> {
        let index = root.join("execution").join("index");
        fs::create_dir_all(&index).map_err(|err| ExecutionAuditError(err.to_string()))?;
        let db_path = index.join("maraton_execution.sqlite3");
        let mut connection =
            Connection::open(&db_path).map_err(|err| ExecutionAuditError(err.to_string()))?;
        apply_migrations(&mut connection)?;
        Ok(Self {
            db_path,
            connection,
        })
    }

    pub fn open_path(db_path: &Path) -> Result<Self, ExecutionAuditError> {
        if let Some(parent) = db_path.parent() {
            fs::create_dir_all(parent).map_err(|err| ExecutionAuditError(err.to_string()))?;
        }
        let mut connection =
            Connection::open(db_path).map_err(|err| ExecutionAuditError(err.to_string()))?;
        apply_migrations(&mut connection)?;
        Ok(Self {
            db_path: db_path.to_path_buf(),
            connection,
        })
    }
}

impl ExecutionAuditStore for SqliteExecutionAuditStore {
    fn write_record(&mut self, record: &ExecutionAuditRecord) -> Result<(), ExecutionAuditError> {
        let tx = self
            .connection
            .transaction()
            .map_err(|err| ExecutionAuditError(err.to_string()))?;
        tx.execute(
            "INSERT INTO tool_execution_audit (
                execution_id, task_id, tool_id, timestamp, decision, risk_level,
                approval_required, approval_result, execution_status, execution_performed,
                duration_ms, error_category, idempotency_result, reason
            ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)",
            params![
                record.execution_id,
                record.task_id,
                record.tool_id,
                record.timestamp,
                record.decision,
                record.risk_level,
                record.approval_required as i64,
                record.approval_result,
                record.execution_status,
                record.execution_performed as i64,
                record.duration_ms as i64,
                record.error_category,
                record.idempotency_result,
                record.reason
            ],
        )
        .map_err(|err| ExecutionAuditError(err.to_string()))?;
        tx.commit()
            .map_err(|err| ExecutionAuditError(err.to_string()))?;
        Ok(())
    }

    fn records(&self) -> Result<Vec<ExecutionAuditRecord>, ExecutionAuditError> {
        let mut statement = self
            .connection
            .prepare(
                "SELECT execution_id, task_id, tool_id, timestamp, decision, risk_level,
                        approval_required, approval_result, execution_status, execution_performed,
                        duration_ms, error_category, idempotency_result, reason
                 FROM tool_execution_audit ORDER BY id ASC",
            )
            .map_err(|err| ExecutionAuditError(err.to_string()))?;
        let rows = statement
            .query_map([], |row| {
                Ok(ExecutionAuditRecord {
                    execution_id: row.get(0)?,
                    task_id: row.get(1)?,
                    tool_id: row.get(2)?,
                    timestamp: row.get(3)?,
                    decision: row.get(4)?,
                    risk_level: row.get(5)?,
                    approval_required: row.get::<_, i64>(6)? != 0,
                    approval_result: row.get(7)?,
                    execution_status: row.get(8)?,
                    execution_performed: row.get::<_, i64>(9)? != 0,
                    duration_ms: row.get::<_, i64>(10)? as u64,
                    error_category: row.get(11)?,
                    idempotency_result: row.get(12)?,
                    reason: row.get(13)?,
                })
            })
            .map_err(|err| ExecutionAuditError(err.to_string()))?;
        let mut items = Vec::new();
        for row in rows {
            items.push(row.map_err(|err| ExecutionAuditError(err.to_string()))?);
        }
        Ok(items)
    }

    fn lookup_idempotency(
        &self,
        key: &str,
    ) -> Result<Option<StoredIdempotency>, ExecutionAuditError> {
        self.connection
            .query_row(
                "SELECT idempotency_key, execution_id, task_id, tool_id, status, result_json,
                        uncertain, side_effect_applied
                 FROM tool_execution_idempotency WHERE idempotency_key = ?1",
                params![key],
                |row| {
                    let status = match row.get::<_, String>(4)?.as_str() {
                        "succeeded" => ExecutionStatus::Succeeded,
                        "failed" => ExecutionStatus::Failed,
                        "timed_out" => ExecutionStatus::TimedOut,
                        "cancelled" => ExecutionStatus::Cancelled,
                        "denied" => ExecutionStatus::Denied,
                        "audit_failed" => ExecutionStatus::AuditFailed,
                        "running" => ExecutionStatus::Running,
                        _ => ExecutionStatus::Pending,
                    };
                    Ok(StoredIdempotency {
                        key: row.get(0)?,
                        execution_id: row.get(1)?,
                        task_id: row.get(2)?,
                        tool_id: row.get(3)?,
                        status,
                        result_json: row.get(5)?,
                        uncertain: row.get::<_, i64>(6)? != 0,
                        side_effect_applied: row.get::<_, i64>(7)? != 0,
                    })
                },
            )
            .optional()
            .map_err(|err| ExecutionAuditError(err.to_string()))
    }

    fn store_idempotency(&mut self, record: &StoredIdempotency) -> Result<(), ExecutionAuditError> {
        let tx = self
            .connection
            .transaction()
            .map_err(|err| ExecutionAuditError(err.to_string()))?;
        tx.execute(
            "INSERT INTO tool_execution_idempotency (
                idempotency_key, execution_id, task_id, tool_id, status, result_json,
                uncertain, side_effect_applied
            ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
            ON CONFLICT(idempotency_key) DO UPDATE SET
                execution_id = excluded.execution_id,
                status = excluded.status,
                result_json = excluded.result_json,
                uncertain = excluded.uncertain,
                side_effect_applied = excluded.side_effect_applied",
            params![
                record.key,
                record.execution_id,
                record.task_id,
                record.tool_id,
                record.status.as_str(),
                record.result_json,
                record.uncertain as i64,
                record.side_effect_applied as i64
            ],
        )
        .map_err(|err| ExecutionAuditError(err.to_string()))?;
        tx.commit()
            .map_err(|err| ExecutionAuditError(err.to_string()))?;
        Ok(())
    }
}

pub struct FailingExecutionAuditStore;

impl ExecutionAuditStore for FailingExecutionAuditStore {
    fn write_record(&mut self, _record: &ExecutionAuditRecord) -> Result<(), ExecutionAuditError> {
        Err(ExecutionAuditError("audit yazımı başarısız".into()))
    }

    fn records(&self) -> Result<Vec<ExecutionAuditRecord>, ExecutionAuditError> {
        Ok(Vec::new())
    }

    fn lookup_idempotency(
        &self,
        _key: &str,
    ) -> Result<Option<StoredIdempotency>, ExecutionAuditError> {
        Ok(None)
    }

    fn store_idempotency(
        &mut self,
        _record: &StoredIdempotency,
    ) -> Result<(), ExecutionAuditError> {
        Err(ExecutionAuditError("audit yazımı başarısız".into()))
    }
}

pub fn record_from_result(result: &ExecutionResult, reason: &str) -> ExecutionAuditRecord {
    ExecutionAuditRecord {
        execution_id: result.execution_id.clone(),
        task_id: result.task_id.clone(),
        tool_id: result.tool_id.clone(),
        timestamp: Utc::now().to_rfc3339_opts(SecondsFormat::Micros, true),
        decision: result.decision.clone(),
        risk_level: result.risk_level.clone(),
        approval_required: result.approval_required,
        approval_result: result.approval_result.clone(),
        execution_status: result.status.as_str().to_string(),
        execution_performed: result.execution_performed,
        duration_ms: result.duration_ms,
        error_category: result.error_category.clone().unwrap_or_default(),
        idempotency_result: result.idempotency_result.clone(),
        reason: reason.to_string(),
    }
}

fn apply_migrations(connection: &mut Connection) -> Result<(), ExecutionAuditError> {
    connection
        .execute_batch("PRAGMA foreign_keys = ON; PRAGMA journal_mode = WAL;")
        .map_err(|err| ExecutionAuditError(err.to_string()))?;
    let tx = connection
        .transaction()
        .map_err(|err| ExecutionAuditError(err.to_string()))?;
    tx.execute(
        "CREATE TABLE IF NOT EXISTS schema_migrations (
            version INTEGER PRIMARY KEY,
            applied_at TEXT NOT NULL
        )",
        [],
    )
    .map_err(|err| ExecutionAuditError(err.to_string()))?;
    let current: i64 = tx
        .query_row("SELECT MAX(version) FROM schema_migrations", [], |row| {
            row.get::<_, Option<i64>>(0)
        })
        .map_err(|err| ExecutionAuditError(err.to_string()))?
        .unwrap_or(0);
    if current < 1 {
        tx.execute_batch(
            r#"
            CREATE TABLE tool_execution_audit (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                execution_id TEXT NOT NULL,
                task_id TEXT NOT NULL,
                tool_id TEXT NOT NULL,
                timestamp TEXT NOT NULL,
                decision TEXT NOT NULL,
                risk_level TEXT NOT NULL,
                approval_required INTEGER NOT NULL,
                approval_result TEXT NOT NULL,
                execution_status TEXT NOT NULL,
                execution_performed INTEGER NOT NULL,
                duration_ms INTEGER NOT NULL,
                error_category TEXT NOT NULL,
                idempotency_result TEXT NOT NULL,
                reason TEXT NOT NULL
            );
            CREATE INDEX idx_execution_audit_task ON tool_execution_audit(task_id);
            CREATE INDEX idx_execution_audit_execution ON tool_execution_audit(execution_id);
            CREATE TABLE tool_execution_idempotency (
                idempotency_key TEXT PRIMARY KEY,
                execution_id TEXT NOT NULL,
                task_id TEXT NOT NULL,
                tool_id TEXT NOT NULL,
                status TEXT NOT NULL,
                result_json TEXT NOT NULL,
                uncertain INTEGER NOT NULL,
                side_effect_applied INTEGER NOT NULL
            );
            "#,
        )
        .map_err(|err| ExecutionAuditError(err.to_string()))?;
        tx.execute(
            "INSERT INTO schema_migrations(version, applied_at) VALUES (?1, ?2)",
            params![1, Utc::now().to_rfc3339_opts(SecondsFormat::Millis, true)],
        )
        .map_err(|err| ExecutionAuditError(err.to_string()))?;
    }
    tx.commit()
        .map_err(|err| ExecutionAuditError(err.to_string()))?;
    Ok(())
}
