use chrono::{SecondsFormat, Utc};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AuditRecord {
    pub timestamp: String,
    pub tool_id: String,
    pub decision: String,
    pub risk_level: String,
    pub reason: String,
    pub approval_required: bool,
    pub execution_performed: bool,
}

pub trait AuditSink {
    fn write(&mut self, record: AuditRecord);
}

#[derive(Debug, Default)]
pub struct InMemoryAuditSink {
    pub records: Vec<AuditRecord>,
}

impl InMemoryAuditSink {
    pub fn new() -> Self {
        Self::default()
    }
}

impl AuditSink for InMemoryAuditSink {
    fn write(&mut self, record: AuditRecord) {
        self.records.push(record);
    }
}

pub fn build_audit_record(
    tool_id: &str,
    decision: &str,
    risk_level: &str,
    reason: &str,
    approval_required: bool,
    execution_performed: bool,
) -> AuditRecord {
    AuditRecord {
        timestamp: Utc::now().to_rfc3339_opts(SecondsFormat::Micros, false),
        tool_id: tool_id.to_string(),
        decision: decision.to_string(),
        risk_level: risk_level.to_string(),
        reason: reason.to_string(),
        approval_required,
        execution_performed,
    }
}
