use crate::models::GatewayResult;
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExecutionStatus {
    Pending,
    Running,
    Succeeded,
    Failed,
    TimedOut,
    Cancelled,
    Denied,
    AuditFailed,
}

impl ExecutionStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::Running => "running",
            Self::Succeeded => "succeeded",
            Self::Failed => "failed",
            Self::TimedOut => "timed_out",
            Self::Cancelled => "cancelled",
            Self::Denied => "denied",
            Self::AuditFailed => "audit_failed",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ExecutionResult {
    pub execution_id: String,
    pub task_id: String,
    pub tool_id: String,
    pub call_id: Option<String>,
    pub status: ExecutionStatus,
    pub decision: String,
    pub reason: String,
    pub output: Option<Value>,
    pub error: Option<String>,
    pub error_category: Option<String>,
    pub execution_performed: bool,
    #[serde(default)]
    pub handler_invoked: bool,
    #[serde(default = "default_side_effect_state")]
    pub side_effect_state: String,
    pub duration_ms: u64,
    pub idempotency_result: String,
    pub approval_required: bool,
    pub approval_result: String,
    pub risk_level: String,
    pub gateway: GatewayResult,
}

fn default_side_effect_state() -> String {
    "none".into()
}

impl ExecutionResult {
    pub fn tool_message(&self) -> String {
        serde_json::json!({
            "execution_id": self.execution_id,
            "tool_id": self.tool_id,
            "status": self.status.as_str(),
            "reason": self.reason,
            "output": self.output,
            "error": self.error,
            "error_category": self.error_category,
            "execution_performed": self.execution_performed,
            "handler_invoked": self.handler_invoked,
            "side_effect_state": self.side_effect_state,
        })
        .to_string()
    }
}

#[derive(Debug, Clone)]
pub struct InvokeRequest {
    pub task_id: String,
    pub call_id: Option<String>,
    pub tool_id: String,
    pub arguments: Value,
    pub granted_permissions: std::collections::HashSet<String>,
    pub approval_id: Option<String>,
    pub requested_risk_level: Option<String>,
    pub raw_model_text: Option<String>,
}
