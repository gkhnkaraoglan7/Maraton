use crate::types::now_rfc3339;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VerificationAuditRecord {
    pub timestamp: String,
    pub task_id: String,
    pub event: String,
    pub detail: String,
}

impl VerificationAuditRecord {
    pub fn new(
        task_id: impl Into<String>,
        event: impl Into<String>,
        detail: impl Into<String>,
    ) -> Self {
        Self {
            timestamp: now_rfc3339(),
            task_id: task_id.into(),
            event: event.into(),
            detail: detail.into(),
        }
    }
}
