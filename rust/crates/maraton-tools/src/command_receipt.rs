use crate::execution::{ExecutionResult, ExecutionStatus};
use crate::terminal::CommandOutcome;
use serde_json::Value;
use sha2::{Digest, Sha256};

/// Gateway'in gerçek yürütme ve audit kaydından ürettiği komut makbuzu.
/// Dışarıdan JSON ile kurulamaz; alanlar kapalıdır.
#[derive(Debug, Clone)]
pub struct CommandExecutionReceipt {
    task_id: String,
    execution_id: String,
    tool_id: String,
    executable: String,
    resolved_path: Option<String>,
    argv_hash: String,
    exit_code: i64,
    stdout: String,
    stderr: String,
    stdout_hash: String,
    stderr_hash: String,
    stdout_truncated: bool,
    stderr_truncated: bool,
    started_at: String,
    finished_at: String,
    timed_out: bool,
    cancelled: bool,
    termination: String,
    execution_status: String,
    execution_performed: bool,
    handler_invoked: bool,
    audit_matched: bool,
}

impl CommandExecutionReceipt {
    pub(crate) fn issue(
        result: &ExecutionResult,
        outcome: &CommandOutcome,
        audit_matched: bool,
    ) -> Result<Self, String> {
        if result.tool_id != "terminal.run" {
            return Err("komut makbuzu yalnızca terminal.run için üretilir".into());
        }
        if !result.handler_invoked {
            return Err("handler çalışmadan komut makbuzu üretilemez".into());
        }
        if !audit_matched {
            return Err("execution audit kaydı makbuzla eşleşmiyor".into());
        }
        if result.idempotency_result == "replayed" {
            return Err("idempotency replay yeni komut kanıtı üretemez".into());
        }
        if matches!(
            result.status,
            ExecutionStatus::Denied | ExecutionStatus::Pending | ExecutionStatus::Running
        ) {
            return Err("başlamamış komuttan makbuz üretilemez".into());
        }
        if outcome.started_at.trim().is_empty() || outcome.finished_at.trim().is_empty() {
            return Err("komut zaman damgası olmadan makbuz üretilemez".into());
        }
        Ok(Self {
            task_id: result.task_id.clone(),
            execution_id: result.execution_id.clone(),
            tool_id: result.tool_id.clone(),
            executable: outcome.executable.clone(),
            resolved_path: outcome.resolved_path.clone(),
            argv_hash: hash_argv(&outcome.argv),
            exit_code: outcome.exit_code,
            stdout: outcome.stdout.clone(),
            stderr: outcome.stderr.clone(),
            stdout_hash: sha256_hex(outcome.stdout.as_bytes()),
            stderr_hash: sha256_hex(outcome.stderr.as_bytes()),
            stdout_truncated: outcome.stdout_truncated,
            stderr_truncated: outcome.stderr_truncated,
            started_at: outcome.started_at.clone(),
            finished_at: outcome.finished_at.clone(),
            timed_out: outcome.timed_out || result.status == ExecutionStatus::TimedOut,
            cancelled: outcome.cancelled || result.status == ExecutionStatus::Cancelled,
            termination: outcome.termination.clone(),
            execution_status: result.status.as_str().to_string(),
            execution_performed: result.execution_performed,
            handler_invoked: result.handler_invoked,
            audit_matched,
        })
    }

    pub fn task_id(&self) -> &str {
        &self.task_id
    }

    pub fn execution_id(&self) -> &str {
        &self.execution_id
    }

    pub fn tool_id(&self) -> &str {
        &self.tool_id
    }

    pub fn executable(&self) -> &str {
        &self.executable
    }

    pub fn resolved_path(&self) -> Option<&str> {
        self.resolved_path.as_deref()
    }

    pub fn argv_hash(&self) -> &str {
        &self.argv_hash
    }

    pub fn exit_code(&self) -> i64 {
        self.exit_code
    }

    pub fn stdout(&self) -> &str {
        &self.stdout
    }

    pub fn stderr(&self) -> &str {
        &self.stderr
    }

    pub fn stdout_hash(&self) -> &str {
        &self.stdout_hash
    }

    pub fn stderr_hash(&self) -> &str {
        &self.stderr_hash
    }

    pub fn stdout_truncated(&self) -> bool {
        self.stdout_truncated
    }

    pub fn stderr_truncated(&self) -> bool {
        self.stderr_truncated
    }

    pub fn started_at(&self) -> &str {
        &self.started_at
    }

    pub fn finished_at(&self) -> &str {
        &self.finished_at
    }

    pub fn timed_out(&self) -> bool {
        self.timed_out
    }

    pub fn cancelled(&self) -> bool {
        self.cancelled
    }

    pub fn termination(&self) -> &str {
        &self.termination
    }

    pub fn execution_status(&self) -> &str {
        &self.execution_status
    }

    pub fn execution_performed(&self) -> bool {
        self.execution_performed
    }

    pub fn handler_invoked(&self) -> bool {
        self.handler_invoked
    }

    pub fn audit_matched(&self) -> bool {
        self.audit_matched
    }
}

pub(crate) fn outcome_from_output(output: &Value) -> Option<CommandOutcome> {
    Some(CommandOutcome {
        ok: output.get("ok").and_then(Value::as_bool).unwrap_or(false),
        executable: output.get("executable")?.as_str()?.to_string(),
        resolved_path: output
            .get("resolved_path")
            .and_then(Value::as_str)
            .map(ToOwned::to_owned),
        argv: output
            .get("argv")
            .and_then(Value::as_array)
            .map(|items| {
                items
                    .iter()
                    .filter_map(Value::as_str)
                    .map(ToOwned::to_owned)
                    .collect()
            })
            .unwrap_or_default(),
        exit_code: output.get("exit_code")?.as_i64()?,
        stdout: output
            .get("stdout")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        stderr: output
            .get("stderr")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        stdout_truncated: output
            .get("stdout_truncated")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        stderr_truncated: output
            .get("stderr_truncated")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        duration_ms: output
            .get("duration_ms")
            .and_then(Value::as_u64)
            .unwrap_or(0),
        pid: output.get("pid").and_then(Value::as_i64).unwrap_or(0),
        error_category: output
            .get("error_category")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        timed_out: output
            .get("timed_out")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        cancelled: output
            .get("cancelled")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        termination: output
            .get("termination")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        started_at: output
            .get("started_at")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        finished_at: output
            .get("finished_at")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
    })
}

fn hash_argv(argv: &[String]) -> String {
    let encoded = serde_json::to_vec(argv).unwrap_or_default();
    sha256_hex(&encoded)
}

fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    digest.iter().map(|byte| format!("{byte:02x}")).collect()
}
