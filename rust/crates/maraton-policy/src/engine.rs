use crate::models::{CallContext, Decision, PolicyConfig, PolicyDecision, RiskLevel};

pub trait ToolView {
    fn tool_id(&self) -> &str;
    fn enabled(&self) -> bool;
    fn risk_level_raw(&self) -> &str;
    fn permissions(&self) -> &[String];
}

pub struct PolicyEngine {
    config: PolicyConfig,
}

impl PolicyEngine {
    pub fn new(config: PolicyConfig) -> Self {
        Self { config }
    }

    pub fn version(&self) -> &str {
        &self.config.version
    }

    pub fn config(&self) -> &PolicyConfig {
        &self.config
    }

    pub fn evaluate(
        &self,
        tool_id: &str,
        tool: Option<&dyn ToolView>,
        context: &CallContext,
    ) -> PolicyDecision {
        if context
            .raw_model_text
            .as_ref()
            .is_some_and(|text| !text.is_empty())
        {
            return self.deny(tool_id, "model_free_text_rejected", "", &[], false);
        }

        let Some(tool) = tool else {
            return self.deny(tool_id, "unknown_tool", "", &[], false);
        };

        if tool.tool_id() != tool_id {
            return self.deny(tool_id, "tool_identity_mismatch", "", &[], false);
        }

        if !tool.enabled() {
            return self.deny(
                tool.tool_id(),
                "disabled_tool",
                tool.risk_level_raw(),
                tool.permissions(),
                false,
            );
        }

        let Some(risk) = RiskLevel::parse(tool.risk_level_raw()) else {
            return self.deny(
                tool.tool_id(),
                "invalid_risk_level",
                tool.risk_level_raw(),
                tool.permissions(),
                false,
            );
        };

        let missing = tool
            .permissions()
            .iter()
            .any(|permission| !context.granted_permissions.contains(permission));
        if missing {
            return self.deny(
                tool.tool_id(),
                "missing_permission",
                risk.as_str(),
                tool.permissions(),
                false,
            );
        }

        let Some(risk_policy) = self.config.risks.get(&risk) else {
            return self.deny(
                tool.tool_id(),
                "invalid_risk_level",
                risk.as_str(),
                tool.permissions(),
                false,
            );
        };

        if risk == RiskLevel::HostControl {
            return self.deny(
                tool.tool_id(),
                "host_control_disabled",
                risk.as_str(),
                tool.permissions(),
                true,
            );
        }

        if !risk_policy.enabled {
            return self.deny(
                tool.tool_id(),
                &format!("{}_disabled", risk.as_str()),
                risk.as_str(),
                tool.permissions(),
                risk_policy.approval_required,
            );
        }

        if let Some(scope) = &context.policy_scope {
            if !scope.contains(&risk) {
                return self.deny(
                    tool.tool_id(),
                    "outside_policy_scope",
                    risk.as_str(),
                    tool.permissions(),
                    risk_policy.approval_required,
                );
            }
        }

        if risk_policy.approval_required && context.approval_id.is_none() {
            return PolicyDecision {
                decision: Decision::RequiresApproval,
                reason: "approval_required".to_string(),
                tool_id: tool.tool_id().to_string(),
                risk_level: risk.as_str().to_string(),
                required_permissions: tool.permissions().to_vec(),
                approval_required: true,
                policy_version: self.config.version.clone(),
            };
        }

        PolicyDecision {
            decision: Decision::Allow,
            reason: "allowed".to_string(),
            tool_id: tool.tool_id().to_string(),
            risk_level: risk.as_str().to_string(),
            required_permissions: tool.permissions().to_vec(),
            approval_required: risk_policy.approval_required,
            policy_version: self.config.version.clone(),
        }
    }

    fn deny(
        &self,
        tool_id: &str,
        reason: &str,
        risk_level: &str,
        permissions: &[String],
        approval_required: bool,
    ) -> PolicyDecision {
        PolicyDecision {
            decision: Decision::Deny,
            reason: reason.to_string(),
            tool_id: tool_id.to_string(),
            risk_level: risk_level.to_string(),
            required_permissions: permissions.to_vec(),
            approval_required,
            policy_version: self.config.version.clone(),
        }
    }
}
