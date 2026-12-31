use crate::models::{ToolDefinition, ToolDefinitionError};
use crate::schema::validate_schema_definition;
use maraton_policy::{IdempotencyBehavior, RiskLevel};
use serde_json::Value;
use std::collections::BTreeMap;
use thiserror::Error;

#[derive(Debug, Error, Clone, PartialEq, Eq)]
#[error("{0}")]
pub struct ToolNotFoundError(pub String);

#[derive(Debug, Default)]
pub struct ToolRegistry {
    tools: BTreeMap<String, ToolDefinition>,
}

impl ToolRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    #[allow(clippy::too_many_arguments)]
    pub fn register(
        &mut self,
        tool_id: &str,
        name: &str,
        description: &str,
        input_schema: Value,
        output_schema: Value,
        permissions: Vec<String>,
        risk_level: &str,
        timeout_seconds: f64,
        verification_method: &str,
        idempotency_behavior: &str,
        enabled: bool,
    ) -> Result<ToolDefinition, ToolDefinitionError> {
        if tool_id.trim().is_empty() {
            return Err(ToolDefinitionError("tool_id zorunludur".into()));
        }
        if self.tools.contains_key(tool_id) {
            return Err(ToolDefinitionError(format!(
                "tool_id zaten kayıtlı: {tool_id}"
            )));
        }
        let parsed_risk = RiskLevel::parse(risk_level)
            .ok_or_else(|| ToolDefinitionError("geçersiz risk_level".into()))?;
        let parsed_idempotency = IdempotencyBehavior::parse(idempotency_behavior)
            .ok_or_else(|| ToolDefinitionError("geçersiz idempotency_behavior".into()))?;
        if timeout_seconds <= 0.0 {
            return Err(ToolDefinitionError(
                "timeout_seconds pozitif olmalıdır".into(),
            ));
        }
        if permissions.iter().any(|item| item.is_empty()) {
            return Err(ToolDefinitionError(
                "permissions string listesi olmalıdır".into(),
            ));
        }
        validate_schema_definition(&input_schema, "$").map_err(|err| ToolDefinitionError(err.0))?;
        validate_schema_definition(&output_schema, "$")
            .map_err(|err| ToolDefinitionError(err.0))?;

        let stored = ToolDefinition {
            tool_id: tool_id.to_string(),
            name: name.to_string(),
            description: description.to_string(),
            input_schema,
            output_schema,
            permissions,
            risk_level: parsed_risk,
            timeout_seconds,
            enabled: false,
            verification_method: verification_method.to_string(),
            idempotency_behavior: parsed_idempotency,
        };
        self.tools.insert(tool_id.to_string(), stored);
        if enabled {
            return self.enable_for_tests(tool_id);
        }
        Ok(self.tools[tool_id].public_copy())
    }

    pub fn enable_for_tests(
        &mut self,
        tool_id: &str,
    ) -> Result<ToolDefinition, ToolDefinitionError> {
        self.set_enabled(tool_id, true)
    }

    pub fn disable_for_tests(
        &mut self,
        tool_id: &str,
    ) -> Result<ToolDefinition, ToolDefinitionError> {
        self.set_enabled(tool_id, false)
    }

    fn set_enabled(
        &mut self,
        tool_id: &str,
        enabled: bool,
    ) -> Result<ToolDefinition, ToolDefinitionError> {
        let current = self
            .get(tool_id)
            .map_err(|_| ToolDefinitionError(tool_id.to_string()))?;
        let mut stored = current;
        stored.enabled = enabled;
        self.tools.insert(tool_id.to_string(), stored.clone());
        Ok(stored.public_copy())
    }

    pub fn get(&self, tool_id: &str) -> Result<ToolDefinition, ToolNotFoundError> {
        self.tools
            .get(tool_id)
            .map(ToolDefinition::public_copy)
            .ok_or_else(|| ToolNotFoundError(tool_id.to_string()))
    }

    pub fn find(&self, tool_id: &str) -> Option<ToolDefinition> {
        self.tools.get(tool_id).map(ToolDefinition::public_copy)
    }

    pub fn registered_ids(&self) -> Vec<String> {
        self.tools.keys().cloned().collect()
    }

    pub fn list_enabled_for_model(&self) -> Vec<ToolDefinition> {
        self.tools
            .values()
            .filter(|tool| tool.enabled)
            .map(ToolDefinition::public_copy)
            .collect()
    }

    pub fn replace_from_model(&self) -> Result<(), ToolDefinitionError> {
        Err(ToolDefinitionError(
            "model araç tanımını değiştiremez".into(),
        ))
    }

    pub fn add_from_model(&self) -> Result<(), ToolDefinitionError> {
        Err(ToolDefinitionError(
            "model araç listesine kayıt ekleyemez".into(),
        ))
    }
}
