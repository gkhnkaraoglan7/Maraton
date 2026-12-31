use maraton_policy::{IdempotencyBehavior, RiskLevel, ToolView};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use thiserror::Error;

#[derive(Debug, Error, Clone, PartialEq, Eq)]
#[error("{0}")]
pub struct ToolDefinitionError(pub String);

#[derive(Debug, Clone)]
pub struct ToolDefinition {
    pub tool_id: String,
    pub name: String,
    pub description: String,
    pub input_schema: Value,
    pub output_schema: Value,
    pub permissions: Vec<String>,
    pub risk_level: RiskLevel,
    pub timeout_seconds: f64,
    pub enabled: bool,
    pub verification_method: String,
    pub idempotency_behavior: IdempotencyBehavior,
}

impl ToolDefinition {
    pub fn public_copy(&self) -> Self {
        self.clone()
    }
}

impl ToolView for ToolDefinition {
    fn tool_id(&self) -> &str {
        &self.tool_id
    }

    fn enabled(&self) -> bool {
        self.enabled
    }

    fn risk_level_raw(&self) -> &str {
        self.risk_level.as_str()
    }

    fn permissions(&self) -> &[String] {
        &self.permissions
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GatewayResult {
    pub status: String,
    pub tool_id: String,
    pub decision: String,
    pub reason: String,
    pub validated_arguments: Option<Value>,
    pub approval_id: Option<String>,
    pub execution_performed: bool,
}
