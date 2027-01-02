use crate::execution::{ExecutionResult, ExecutionStatus};
use chrono::{SecondsFormat, Utc};
use rusqlite::{params, Connection, OptionalExtension, TransactionBehavior};
use std::fs;
use std::path::{Path, PathBuf};
use thiserror::Error;

pub const EXECUTION_SCHEMA_VERSION: i64 = 4;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommandReceiptBinding {
    pub execution_id: String,
    pub task_id: String,
    pub tool_id: String,
    pub payload_sha256: String,
    pub execution_status: String,
    pub handler_invoked: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BrowserReceiptBinding {
    pub execution_id: String,
    pub task_id: String,
    pub tool_id: String,
    pub payload_sha256: String,
    pub execution_status: String,
    pub handler_invoked: bool,
}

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
    pub handler_invoked: bool,
    pub side_effect_state: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReservationAttempt {
    Acquired,
    Occupied(StoredIdempotency),
}

pub trait ExecutionAuditStore {
    fn write_record(&mut self, record: &ExecutionAuditRecord) -> Result<(), ExecutionAuditError>;
    fn records(&self) -> Result<Vec<ExecutionAuditRecord>, ExecutionAuditError>;
    fn lookup_idempotency(
        &self,
        key: &str,
    ) -> Result<Option<StoredIdempotency>, ExecutionAuditError>;
    fn store_idempotency(&mut self, record: &StoredIdempotency) -> Result<(), ExecutionAuditError>;
    fn reserve_idempotency(
        &mut self,
        key: &str,
        execution_id: &str,
        task_id: &str,
        tool_id: &str,
    ) -> Result<ReservationAttempt, ExecutionAuditError>;
    fn mark_handler_started(
        &mut self,
        key: &str,
        execution_id: &str,
    ) -> Result<(), ExecutionAuditError>;
    fn complete_idempotency(
        &mut self,
        record: &StoredIdempotency,
    ) -> Result<(), ExecutionAuditError>;
    fn invalidate_task_tool_idempotency(
        &mut self,
        task_id: &str,
        tool_ids: &[String],
    ) -> Result<(), ExecutionAuditError>;
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredIdempotency {
    pub key: String,
    pub execution_id: String,
    pub task_id: String,
    pub tool_id: String,
    pub status: ExecutionStatus,
    pub result_json: String,
    pub uncertain: bool,
    pub side_effect_applied: bool,
    pub reservation_state: String,
    pub handler_invoked: bool,
    pub side_effect_state: String,
}

impl StoredIdempotency {
    pub fn blocks_retry(&self) -> bool {
        self.uncertain
            || self.handler_invoked
            || matches!(
                self.reservation_state.as_str(),
                "reserved" | "handler_started" | "uncertain"
            )
    }

    pub fn retryable_definite_precondition_failure(&self) -> bool {
        if self.uncertain || self.status != ExecutionStatus::Failed {
            return false;
        }
        let Ok(value) = serde_json::from_str::<serde_json::Value>(&self.result_json) else {
            return false;
        };
        retryable_precondition_error(value.get("error").and_then(serde_json::Value::as_str))
    }
}

pub fn retryable_precondition_error(error: Option<&str>) -> bool {
    matches!(
        error,
        Some(
            "browser_not_running"
                | "browser_process_exited"
                | "browser_session_invalid"
                | "browser_runtime_unavailable"
                | "kayıt skill değil"
                | "test edilmemiş skill active olamaz"
                | "geçersiz skill geçişi"
                | "verified için test kanıtı gerekir"
                | "geçersiz skill yaşam döngüsü"
                | "test edilmemiş araç active olamaz"
                | "created araç yok"
                | "created araç yalnızca gözlem araçlarını sarabilir"
                | "tool_id created. ile başlamalıdır"
                | "doğrulanmış skill içeriği değiştirilemez"
                | "finding kaynak dosyada yok; uydurma kayıt reddedildi"
        )
    )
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
        Self::open_path(&db_path)
    }

    pub fn bind_command_receipt(
        &mut self,
        binding: &CommandReceiptBinding,
    ) -> Result<(), ExecutionAuditError> {
        if binding.execution_id.trim().is_empty()
            || binding.task_id.trim().is_empty()
            || binding.tool_id != "terminal.run"
            || !binding.handler_invoked
            || binding.payload_sha256.len() != 64
            || !binding
                .payload_sha256
                .chars()
                .all(|ch| ch.is_ascii_hexdigit())
        {
            return Err(ExecutionAuditError("komut makbuz bağı geçersiz".into()));
        }
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|err| ExecutionAuditError(err.to_string()))?;
        let existing: Option<(String, String, String, String, i64)> = tx
            .query_row(
                "SELECT task_id, tool_id, payload_sha256, execution_status, handler_invoked
                 FROM command_execution_receipt WHERE execution_id = ?1",
                params![binding.execution_id],
                |row| {
                    Ok((
                        row.get(0)?,
                        row.get(1)?,
                        row.get(2)?,
                        row.get(3)?,
                        row.get(4)?,
                    ))
                },
            )
            .optional()
            .map_err(|err| ExecutionAuditError(err.to_string()))?;
        if let Some((task_id, tool_id, payload_sha256, execution_status, handler_invoked)) =
            existing
        {
            if task_id == binding.task_id
                && tool_id == binding.tool_id
                && payload_sha256 == binding.payload_sha256
                && execution_status == binding.execution_status
                && (handler_invoked != 0) == binding.handler_invoked
            {
                tx.commit()
                    .map_err(|err| ExecutionAuditError(err.to_string()))?;
                return Ok(());
            }
            return Err(ExecutionAuditError(
                "aynı execution_id için farklı komut kanıtı reddedildi".into(),
            ));
        }
        tx.execute(
            "INSERT INTO command_execution_receipt (
                execution_id, task_id, tool_id, payload_sha256, execution_status,
                handler_invoked, created_at
            ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![
                binding.execution_id,
                binding.task_id,
                binding.tool_id,
                binding.payload_sha256,
                binding.execution_status,
                binding.handler_invoked as i64,
                Utc::now().to_rfc3339_opts(SecondsFormat::Millis, true)
            ],
        )
        .map_err(|err| ExecutionAuditError(err.to_string()))?;
        tx.commit()
            .map_err(|err| ExecutionAuditError(err.to_string()))?;
        Ok(())
    }

    pub fn command_receipt(
        &self,
        execution_id: &str,
    ) -> Result<Option<CommandReceiptBinding>, ExecutionAuditError> {
        self.connection
            .query_row(
                "SELECT execution_id, task_id, tool_id, payload_sha256, execution_status,
                        handler_invoked
                 FROM command_execution_receipt WHERE execution_id = ?1",
                params![execution_id],
                |row| {
                    Ok(CommandReceiptBinding {
                        execution_id: row.get(0)?,
                        task_id: row.get(1)?,
                        tool_id: row.get(2)?,
                        payload_sha256: row.get(3)?,
                        execution_status: row.get(4)?,
                        handler_invoked: row.get::<_, i64>(5)? != 0,
                    })
                },
            )
            .optional()
            .map_err(|err| ExecutionAuditError(err.to_string()))
    }

    pub fn bind_browser_receipt(
        &mut self,
        binding: &BrowserReceiptBinding,
    ) -> Result<(), ExecutionAuditError> {
        if binding.execution_id.trim().is_empty()
            || binding.task_id.trim().is_empty()
            || !crate::browser_receipt::is_browser_observation_tool(&binding.tool_id)
            || !binding.handler_invoked
            || binding.payload_sha256.len() != 64
            || !binding
                .payload_sha256
                .chars()
                .all(|ch| ch.is_ascii_hexdigit())
        {
            return Err(ExecutionAuditError("browser makbuz bağı geçersiz".into()));
        }
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|err| ExecutionAuditError(err.to_string()))?;
        let existing: Option<(String, String, String, String, i64)> = tx
            .query_row(
                "SELECT task_id, tool_id, payload_sha256, execution_status, handler_invoked
                 FROM browser_execution_receipt WHERE execution_id = ?1",
                params![binding.execution_id],
                |row| {
                    Ok((
                        row.get(0)?,
                        row.get(1)?,
                        row.get(2)?,
                        row.get(3)?,
                        row.get(4)?,
                    ))
                },
            )
            .optional()
            .map_err(|err| ExecutionAuditError(err.to_string()))?;
        if let Some((task_id, tool_id, payload_sha256, execution_status, handler_invoked)) =
            existing
        {
            if task_id == binding.task_id
                && tool_id == binding.tool_id
                && payload_sha256 == binding.payload_sha256
                && execution_status == binding.execution_status
                && (handler_invoked != 0) == binding.handler_invoked
            {
                tx.commit()
                    .map_err(|err| ExecutionAuditError(err.to_string()))?;
                return Ok(());
            }
            return Err(ExecutionAuditError(
                "aynı execution_id için farklı browser kanıtı reddedildi".into(),
            ));
        }
        tx.execute(
            "INSERT INTO browser_execution_receipt (
                execution_id, task_id, tool_id, payload_sha256, execution_status,
                handler_invoked, created_at
            ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![
                binding.execution_id,
                binding.task_id,
                binding.tool_id,
                binding.payload_sha256,
                binding.execution_status,
                binding.handler_invoked as i64,
                Utc::now().to_rfc3339_opts(SecondsFormat::Millis, true)
            ],
        )
        .map_err(|err| ExecutionAuditError(err.to_string()))?;
        tx.commit()
            .map_err(|err| ExecutionAuditError(err.to_string()))?;
        Ok(())
    }

    pub fn browser_receipt(
        &self,
        execution_id: &str,
    ) -> Result<Option<BrowserReceiptBinding>, ExecutionAuditError> {
        self.connection
            .query_row(
                "SELECT execution_id, task_id, tool_id, payload_sha256, execution_status,
                        handler_invoked
                 FROM browser_execution_receipt WHERE execution_id = ?1",
                params![execution_id],
                |row| {
                    Ok(BrowserReceiptBinding {
                        execution_id: row.get(0)?,
                        task_id: row.get(1)?,
                        tool_id: row.get(2)?,
                        payload_sha256: row.get(3)?,
                        execution_status: row.get(4)?,
                        handler_invoked: row.get::<_, i64>(5)? != 0,
                    })
                },
            )
            .optional()
            .map_err(|err| ExecutionAuditError(err.to_string()))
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
                duration_ms, error_category, idempotency_result, reason,
                handler_invoked, side_effect_state
            ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16)",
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
                record.reason,
                record.handler_invoked as i64,
                record.side_effect_state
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
                        duration_ms, error_category, idempotency_result, reason,
                        handler_invoked, side_effect_state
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
                    handler_invoked: row.get::<_, i64>(14).unwrap_or(0) != 0,
                    side_effect_state: row.get::<_, String>(15).unwrap_or_else(|_| "none".into()),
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
        lookup_idempotency_conn(&self.connection, key)
    }

    fn store_idempotency(&mut self, record: &StoredIdempotency) -> Result<(), ExecutionAuditError> {
        self.complete_idempotency(record)
    }

    fn reserve_idempotency(
        &mut self,
        key: &str,
        execution_id: &str,
        task_id: &str,
        tool_id: &str,
    ) -> Result<ReservationAttempt, ExecutionAuditError> {
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|err| ExecutionAuditError(err.to_string()))?;
        if let Some(existing) = lookup_idempotency_tx(&tx, key)? {
            if existing.retryable_definite_precondition_failure() {
                tx.execute(
                    "DELETE FROM tool_execution_idempotency WHERE idempotency_key = ?1",
                    params![key],
                )
                .map_err(|err| ExecutionAuditError(err.to_string()))?;
            } else {
                tx.commit()
                    .map_err(|err| ExecutionAuditError(err.to_string()))?;
                return Ok(ReservationAttempt::Occupied(existing));
            }
        }
        tx.execute(
            "INSERT INTO tool_execution_idempotency (
                idempotency_key, execution_id, task_id, tool_id, status, result_json,
                uncertain, side_effect_applied, reservation_state, handler_invoked,
                side_effect_state
            ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
            params![
                key,
                execution_id,
                task_id,
                tool_id,
                ExecutionStatus::Pending.as_str(),
                "{}",
                1,
                0,
                "reserved",
                0,
                "none"
            ],
        )
        .map_err(|err| ExecutionAuditError(err.to_string()))?;
        tx.commit()
            .map_err(|err| ExecutionAuditError(err.to_string()))?;
        Ok(ReservationAttempt::Acquired)
    }

    fn mark_handler_started(
        &mut self,
        key: &str,
        execution_id: &str,
    ) -> Result<(), ExecutionAuditError> {
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|err| ExecutionAuditError(err.to_string()))?;
        let changed = tx
            .execute(
                "UPDATE tool_execution_idempotency
                 SET status = ?1, reservation_state = 'handler_started',
                     handler_invoked = 1, uncertain = 1, side_effect_state = 'possible'
                 WHERE idempotency_key = ?2 AND execution_id = ?3
                   AND reservation_state = 'reserved'",
                params![ExecutionStatus::Running.as_str(), key, execution_id],
            )
            .map_err(|err| ExecutionAuditError(err.to_string()))?;
        if changed != 1 {
            return Err(ExecutionAuditError(
                "idempotency rezervasyonu sahibi handler başlatamadı".into(),
            ));
        }
        tx.commit()
            .map_err(|err| ExecutionAuditError(err.to_string()))?;
        Ok(())
    }

    fn complete_idempotency(
        &mut self,
        record: &StoredIdempotency,
    ) -> Result<(), ExecutionAuditError> {
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|err| ExecutionAuditError(err.to_string()))?;
        let changed = tx
            .execute(
                "UPDATE tool_execution_idempotency
                 SET status = ?1, result_json = ?2, uncertain = ?3, side_effect_applied = ?4,
                     reservation_state = ?5, handler_invoked = ?6, side_effect_state = ?7
                 WHERE idempotency_key = ?8 AND execution_id = ?9",
                params![
                    record.status.as_str(),
                    record.result_json,
                    record.uncertain as i64,
                    record.side_effect_applied as i64,
                    record.reservation_state,
                    record.handler_invoked as i64,
                    record.side_effect_state,
                    record.key,
                    record.execution_id
                ],
            )
            .map_err(|err| ExecutionAuditError(err.to_string()))?;
        if changed != 1 {
            return Err(ExecutionAuditError(
                "idempotency kaydı rezervasyon sahibi olmadan güncellenemez".into(),
            ));
        }
        tx.commit()
            .map_err(|err| ExecutionAuditError(err.to_string()))?;
        Ok(())
    }

    fn invalidate_task_tool_idempotency(
        &mut self,
        task_id: &str,
        tool_ids: &[String],
    ) -> Result<(), ExecutionAuditError> {
        if tool_ids.is_empty() {
            return Ok(());
        }
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|err| ExecutionAuditError(err.to_string()))?;
        for tool_id in tool_ids {
            tx.execute(
                "DELETE FROM tool_execution_idempotency WHERE task_id = ?1 AND tool_id = ?2",
                params![task_id, tool_id],
            )
            .map_err(|err| ExecutionAuditError(err.to_string()))?;
        }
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

    fn reserve_idempotency(
        &mut self,
        _key: &str,
        _execution_id: &str,
        _task_id: &str,
        _tool_id: &str,
    ) -> Result<ReservationAttempt, ExecutionAuditError> {
        Err(ExecutionAuditError("audit rezervasyonu başarısız".into()))
    }

    fn mark_handler_started(
        &mut self,
        _key: &str,
        _execution_id: &str,
    ) -> Result<(), ExecutionAuditError> {
        Err(ExecutionAuditError("audit yazımı başarısız".into()))
    }

    fn complete_idempotency(
        &mut self,
        _record: &StoredIdempotency,
    ) -> Result<(), ExecutionAuditError> {
        Err(ExecutionAuditError("audit yazımı başarısız".into()))
    }

    fn invalidate_task_tool_idempotency(
        &mut self,
        _task_id: &str,
        _tool_ids: &[String],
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
        handler_invoked: result.handler_invoked,
        side_effect_state: result.side_effect_state.clone(),
    }
}

fn lookup_idempotency_conn(
    connection: &Connection,
    key: &str,
) -> Result<Option<StoredIdempotency>, ExecutionAuditError> {
    connection
        .query_row(
            "SELECT idempotency_key, execution_id, task_id, tool_id, status, result_json,
                    uncertain, side_effect_applied, reservation_state, handler_invoked,
                    side_effect_state
             FROM tool_execution_idempotency WHERE idempotency_key = ?1",
            params![key],
            map_stored,
        )
        .optional()
        .map_err(|err| ExecutionAuditError(err.to_string()))
}

fn lookup_idempotency_tx(
    tx: &rusqlite::Transaction<'_>,
    key: &str,
) -> Result<Option<StoredIdempotency>, ExecutionAuditError> {
    tx.query_row(
        "SELECT idempotency_key, execution_id, task_id, tool_id, status, result_json,
                uncertain, side_effect_applied, reservation_state, handler_invoked,
                side_effect_state
         FROM tool_execution_idempotency WHERE idempotency_key = ?1",
        params![key],
        map_stored,
    )
    .optional()
    .map_err(|err| ExecutionAuditError(err.to_string()))
}

fn map_stored(row: &rusqlite::Row<'_>) -> rusqlite::Result<StoredIdempotency> {
    let status = parse_status(&row.get::<_, String>(4)?);
    let reservation_state = row
        .get::<_, String>(8)
        .unwrap_or_else(|_| "completed".into());
    let handler_invoked = row.get::<_, i64>(9).unwrap_or(0) != 0;
    let mut uncertain = row.get::<_, i64>(6)? != 0;
    if matches!(
        reservation_state.as_str(),
        "reserved" | "handler_started" | "uncertain"
    ) {
        uncertain = true;
    }
    Ok(StoredIdempotency {
        key: row.get(0)?,
        execution_id: row.get(1)?,
        task_id: row.get(2)?,
        tool_id: row.get(3)?,
        status,
        result_json: row.get(5)?,
        uncertain,
        side_effect_applied: row.get::<_, i64>(7)? != 0,
        reservation_state,
        handler_invoked,
        side_effect_state: row.get::<_, String>(10).unwrap_or_else(|_| "none".into()),
    })
}

fn parse_status(value: &str) -> ExecutionStatus {
    match value {
        "succeeded" => ExecutionStatus::Succeeded,
        "failed" => ExecutionStatus::Failed,
        "timed_out" => ExecutionStatus::TimedOut,
        "cancelled" => ExecutionStatus::Cancelled,
        "denied" => ExecutionStatus::Denied,
        "audit_failed" => ExecutionStatus::AuditFailed,
        "running" => ExecutionStatus::Running,
        _ => ExecutionStatus::Pending,
    }
}

fn apply_migrations(connection: &mut Connection) -> Result<(), ExecutionAuditError> {
    connection
        .execute_batch(
            "PRAGMA foreign_keys = ON; PRAGMA journal_mode = WAL; PRAGMA busy_timeout = 5000;",
        )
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
    if current < 2 {
        migrate_to_v2(&tx)?;
        tx.execute(
            "INSERT INTO schema_migrations(version, applied_at) VALUES (?1, ?2)",
            params![2, Utc::now().to_rfc3339_opts(SecondsFormat::Millis, true)],
        )
        .map_err(|err| ExecutionAuditError(err.to_string()))?;
    }
    if current < 3 {
        migrate_to_v3(&tx)?;
        tx.execute(
            "INSERT INTO schema_migrations(version, applied_at) VALUES (?1, ?2)",
            params![3, Utc::now().to_rfc3339_opts(SecondsFormat::Millis, true)],
        )
        .map_err(|err| ExecutionAuditError(err.to_string()))?;
    }
    if current < 4 {
        migrate_to_v4(&tx)?;
        tx.execute(
            "INSERT INTO schema_migrations(version, applied_at) VALUES (?1, ?2)",
            params![4, Utc::now().to_rfc3339_opts(SecondsFormat::Millis, true)],
        )
        .map_err(|err| ExecutionAuditError(err.to_string()))?;
    }
    tx.commit()
        .map_err(|err| ExecutionAuditError(err.to_string()))?;
    Ok(())
}

fn migrate_to_v2(tx: &rusqlite::Transaction<'_>) -> Result<(), ExecutionAuditError> {
    add_column_if_missing(
        tx,
        "tool_execution_audit",
        "handler_invoked",
        "INTEGER NOT NULL DEFAULT 0",
    )?;
    add_column_if_missing(
        tx,
        "tool_execution_audit",
        "side_effect_state",
        "TEXT NOT NULL DEFAULT 'none'",
    )?;
    add_column_if_missing(
        tx,
        "tool_execution_idempotency",
        "reservation_state",
        "TEXT NOT NULL DEFAULT 'completed'",
    )?;
    add_column_if_missing(
        tx,
        "tool_execution_idempotency",
        "handler_invoked",
        "INTEGER NOT NULL DEFAULT 0",
    )?;
    add_column_if_missing(
        tx,
        "tool_execution_idempotency",
        "side_effect_state",
        "TEXT NOT NULL DEFAULT 'none'",
    )?;
    tx.execute_batch(
        r#"
        UPDATE tool_execution_audit
           SET handler_invoked = CASE WHEN execution_performed = 1 THEN 1 ELSE handler_invoked END,
               side_effect_state = CASE
                   WHEN execution_performed = 1 THEN 'applied'
                   ELSE side_effect_state
               END;
        UPDATE tool_execution_idempotency
           SET reservation_state = CASE
                   WHEN status IN ('succeeded', 'failed', 'timed_out', 'cancelled', 'denied', 'audit_failed')
                       THEN 'completed'
                   WHEN status = 'running' THEN 'handler_started'
                   ELSE reservation_state
               END,
               handler_invoked = CASE
                   WHEN status IN ('succeeded', 'failed', 'timed_out', 'cancelled', 'running')
                       THEN 1
                   ELSE handler_invoked
               END,
               side_effect_state = CASE
                   WHEN status = 'succeeded' THEN 'applied'
                   WHEN uncertain = 1 OR status IN ('timed_out', 'cancelled', 'running') THEN 'unknown'
                   WHEN status = 'failed' THEN 'possible'
                   ELSE side_effect_state
               END,
               uncertain = CASE
                   WHEN status IN ('running', 'timed_out', 'cancelled') THEN 1
                   ELSE uncertain
               END;
        "#,
    )
    .map_err(|err| ExecutionAuditError(err.to_string()))?;
    Ok(())
}

fn migrate_to_v3(tx: &rusqlite::Transaction<'_>) -> Result<(), ExecutionAuditError> {
    tx.execute_batch(
        r#"
        CREATE TABLE IF NOT EXISTS command_execution_receipt (
            execution_id TEXT PRIMARY KEY,
            task_id TEXT NOT NULL,
            tool_id TEXT NOT NULL,
            payload_sha256 TEXT NOT NULL,
            execution_status TEXT NOT NULL,
            handler_invoked INTEGER NOT NULL,
            created_at TEXT NOT NULL
        );
        CREATE INDEX IF NOT EXISTS idx_command_receipt_task
            ON command_execution_receipt(task_id);
        "#,
    )
    .map_err(|err| ExecutionAuditError(err.to_string()))?;
    Ok(())
}

fn migrate_to_v4(tx: &rusqlite::Transaction<'_>) -> Result<(), ExecutionAuditError> {
    tx.execute_batch(
        r#"
        CREATE TABLE IF NOT EXISTS browser_execution_receipt (
            execution_id TEXT PRIMARY KEY,
            task_id TEXT NOT NULL,
            tool_id TEXT NOT NULL,
            payload_sha256 TEXT NOT NULL,
            execution_status TEXT NOT NULL,
            handler_invoked INTEGER NOT NULL,
            created_at TEXT NOT NULL
        );
        CREATE INDEX IF NOT EXISTS idx_browser_receipt_task
            ON browser_execution_receipt(task_id);
        "#,
    )
    .map_err(|err| ExecutionAuditError(err.to_string()))?;
    Ok(())
}

fn add_column_if_missing(
    tx: &rusqlite::Transaction<'_>,
    table: &str,
    column: &str,
    definition: &str,
) -> Result<(), ExecutionAuditError> {
    let mut statement = tx
        .prepare(&format!("PRAGMA table_info({table})"))
        .map_err(|err| ExecutionAuditError(err.to_string()))?;
    let exists = statement
        .query_map([], |row| row.get::<_, String>(1))
        .map_err(|err| ExecutionAuditError(err.to_string()))?
        .filter_map(Result::ok)
        .any(|name| name == column);
    drop(statement);
    if !exists {
        tx.execute(
            &format!("ALTER TABLE {table} ADD COLUMN {column} {definition}"),
            [],
        )
        .map_err(|err| ExecutionAuditError(err.to_string()))?;
    }
    Ok(())
}
