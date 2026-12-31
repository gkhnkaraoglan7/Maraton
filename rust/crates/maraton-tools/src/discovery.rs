use crate::registry::ToolRegistry;
use maraton_policy::{CallContext, Decision, PolicyEngine, RiskLevel};
use serde_json::Value;
use std::collections::HashSet;

#[derive(Debug, Clone, PartialEq)]
pub struct ModelToolView {
    pub tool_id: String,
    pub name: String,
    pub description: String,
    pub input_schema: Value,
}

pub fn discover_tools_for_model(
    registry: &ToolRegistry,
    policy: &PolicyEngine,
    granted_permissions: HashSet<String>,
    policy_scope: Option<HashSet<RiskLevel>>,
) -> Vec<ModelToolView> {
    let context = CallContext {
        granted_permissions,
        approval_id: None,
        requested_risk_level: None,
        raw_model_text: None,
        policy_scope,
    };
    let mut visible = Vec::new();
    for tool_id in registry.registered_ids() {
        let Some(tool) = registry.find(&tool_id) else {
            continue;
        };
        let decision = policy.evaluate(&tool.tool_id, Some(&tool), &context);
        if decision.decision == Decision::Deny {
            continue;
        }
        if decision.decision != Decision::Allow && decision.decision != Decision::RequiresApproval {
            continue;
        }
        visible.push(ModelToolView {
            tool_id: tool.tool_id,
            name: tool.name,
            description: tool.description,
            input_schema: tool.input_schema,
        });
    }
    visible
}
