use crate::discovery::{discover_tools_for_model, ModelToolView};
use crate::models::GatewayResult;
use crate::registry::ToolRegistry;
use crate::schema::validate_instance;
use maraton_policy::{
    build_audit_record, verify_approval, ApprovalProvider, AuditRecord, AuditSink, CallContext,
    Decision, DenyAllApprovalProvider, InMemoryApprovalProvider, InMemoryAuditSink, PolicyEngine,
    RiskLevel,
};
use serde_json::Value;
use std::cell::RefCell;
use std::collections::HashSet;
use std::rc::Rc;

pub struct ToolGateway {
    registry: ToolRegistry,
    policy: Rc<PolicyEngine>,
    approval_provider: Box<dyn ApprovalProviderMut>,
    audit: Rc<RefCell<InMemoryAuditSink>>,
}

pub trait ApprovalProviderMut: ApprovalProvider {
    fn consume_mut(&mut self, approval_id: &str);
}

impl ApprovalProviderMut for DenyAllApprovalProvider {
    fn consume_mut(&mut self, approval_id: &str) {
        self.consume(approval_id);
    }
}

impl ApprovalProviderMut for maraton_policy::InMemoryApprovalProvider {
    fn consume_mut(&mut self, approval_id: &str) {
        self.consume(approval_id);
    }
}

impl ToolGateway {
    pub fn new(registry: ToolRegistry, policy: PolicyEngine) -> Self {
        Self::from_shared_policy(registry, Rc::new(policy))
    }

    pub fn from_shared_policy(registry: ToolRegistry, policy: Rc<PolicyEngine>) -> Self {
        Self {
            registry,
            policy,
            approval_provider: Box::new(DenyAllApprovalProvider),
            audit: Rc::new(RefCell::new(InMemoryAuditSink::new())),
        }
    }

    pub fn policy(&self) -> &PolicyEngine {
        self.policy.as_ref()
    }

    pub fn shared_policy(&self) -> Rc<PolicyEngine> {
        Rc::clone(&self.policy)
    }

    pub fn with_approval_provider(mut self, provider: Box<dyn ApprovalProviderMut>) -> Self {
        self.approval_provider = provider;
        self
    }

    pub fn with_in_memory_approvals(mut self, provider: InMemoryApprovalProvider) -> Self {
        self.approval_provider = Box::new(provider);
        self
    }

    pub fn audit_records(&self) -> Vec<AuditRecord> {
        self.audit.borrow().records.clone()
    }

    pub fn registry(&self) -> &ToolRegistry {
        &self.registry
    }

    pub fn registry_mut(&mut self) -> &mut ToolRegistry {
        &mut self.registry
    }

    pub fn prepare_call(
        &mut self,
        tool_id: &str,
        arguments: &Value,
        granted_permissions: HashSet<String>,
        approval_id: Option<String>,
        requested_risk_level: Option<String>,
        raw_model_text: Option<String>,
        policy_scope: Option<HashSet<RiskLevel>>,
    ) -> GatewayResult {
        let context = CallContext {
            granted_permissions,
            approval_id: approval_id.clone(),
            requested_risk_level,
            raw_model_text,
            policy_scope,
        };
        let result = self.decide(tool_id, arguments, &context);
        if result.execution_performed {
            panic!("gateway yürütme yapamaz");
        }
        let approval_required = result.decision == Decision::RequiresApproval.as_str()
            || result.reason.ends_with("_disabled")
            || result.reason == "host_control_disabled";
        self.audit.borrow_mut().write(build_audit_record(
            &result.tool_id,
            &result.decision,
            &self.risk_for_audit(tool_id),
            &result.reason,
            approval_required,
            false,
        ));
        result
    }

    pub fn list_tools_for_model(
        &self,
        granted_permissions: HashSet<String>,
        policy_scope: Option<HashSet<RiskLevel>>,
    ) -> Vec<ModelToolView> {
        discover_tools_for_model(
            &self.registry,
            self.policy.as_ref(),
            granted_permissions,
            policy_scope,
        )
    }

    pub fn execute(&self, _tool_id: &str, _arguments: &Value) -> Result<(), String> {
        Err("bu fazda araç yürütme yolu yoktur".into())
    }

    fn decide(&mut self, tool_id: &str, arguments: &Value, context: &CallContext) -> GatewayResult {
        let tool = self.registry.find(tool_id);
        let Some(tool) = tool else {
            let decision = self.policy.evaluate(tool_id, None, context);
            return result_from_decision(&decision, None, None);
        };

        if !tool.enabled {
            let decision = self.policy.evaluate(tool_id, Some(&tool), context);
            return result_from_decision(&decision, None, None);
        }

        if !arguments.is_object() {
            return GatewayResult {
                status: "denied".into(),
                tool_id: tool_id.to_string(),
                decision: Decision::Deny.as_str().into(),
                reason: "invalid_arguments".into(),
                validated_arguments: None,
                approval_id: None,
                execution_performed: false,
            };
        }

        if validate_instance(arguments, &tool.input_schema, "$").is_err() {
            return GatewayResult {
                status: "denied".into(),
                tool_id: tool_id.to_string(),
                decision: Decision::Deny.as_str().into(),
                reason: "schema_validation_failed".into(),
                validated_arguments: None,
                approval_id: None,
                execution_performed: false,
            };
        }

        let validated = arguments.clone();
        let decision = self.policy.evaluate(tool_id, Some(&tool), context);
        if decision.decision == Decision::Deny {
            return result_from_decision(&decision, Some(validated), None);
        }

        if decision.decision == Decision::RequiresApproval
            || (decision.approval_required && context.approval_id.is_some())
        {
            let Some(approval_id) = context.approval_id.as_deref() else {
                return result_from_decision(&decision, Some(validated), None);
            };
            match verify_approval(
                Some(self.approval_provider.as_ref()),
                Some(approval_id),
                tool_id,
                &validated,
                None,
            ) {
                Ok(approval) => {
                    if approval.single_use {
                        self.approval_provider.consume_mut(&approval.approval_id);
                    }
                    GatewayResult {
                        status: "prepared".into(),
                        tool_id: tool_id.to_string(),
                        decision: Decision::Allow.as_str().into(),
                        reason: "allowed_with_approval".into(),
                        validated_arguments: Some(validated),
                        approval_id: Some(approval.approval_id),
                        execution_performed: false,
                    }
                }
                Err(_) => GatewayResult {
                    status: "denied".into(),
                    tool_id: tool_id.to_string(),
                    decision: Decision::Deny.as_str().into(),
                    reason: "approval_invalid".into(),
                    validated_arguments: Some(validated),
                    approval_id: Some(approval_id.to_string()),
                    execution_performed: false,
                },
            }
        } else if decision.decision == Decision::Allow {
            GatewayResult {
                status: "prepared".into(),
                tool_id: tool_id.to_string(),
                decision: Decision::Allow.as_str().into(),
                reason: decision.reason,
                validated_arguments: Some(validated),
                approval_id: None,
                execution_performed: false,
            }
        } else {
            GatewayResult {
                status: "denied".into(),
                tool_id: tool_id.to_string(),
                decision: Decision::Deny.as_str().into(),
                reason: "unknown_decision".into(),
                validated_arguments: Some(validated),
                approval_id: None,
                execution_performed: false,
            }
        }
    }

    fn risk_for_audit(&self, tool_id: &str) -> String {
        self.registry
            .find(tool_id)
            .map(|tool| tool.risk_level.as_str().to_string())
            .unwrap_or_default()
    }
}

fn result_from_decision(
    decision: &maraton_policy::PolicyDecision,
    validated: Option<Value>,
    approval_id: Option<String>,
) -> GatewayResult {
    let status = match decision.decision {
        Decision::Allow => "prepared",
        Decision::Deny => "denied",
        Decision::RequiresApproval => "requires_approval",
    };
    GatewayResult {
        status: status.into(),
        tool_id: decision.tool_id.clone(),
        decision: decision.decision.as_str().into(),
        reason: decision.reason.clone(),
        validated_arguments: validated,
        approval_id,
        execution_performed: false,
    }
}
