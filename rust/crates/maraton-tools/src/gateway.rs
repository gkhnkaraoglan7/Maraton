use crate::audit_store::{record_from_result, ExecutionAuditStore, SqliteExecutionAuditStore};
use crate::browser_receipt::{
    is_browser_observation_tool, observation_matches_output, BrowserExecutionReceipt,
};
use crate::cancel::ExecutionCancel;
use crate::command_receipt::{outcome_from_output, CommandExecutionReceipt};
use crate::discovery::{discover_tools_for_model, ModelToolView};
use crate::execution::{ExecutionResult, ExecutionStatus, InvokeRequest};
use crate::executor::ToolExecutor;
use crate::handler::ToolHandler;
use crate::models::GatewayResult;
use crate::registry::ToolRegistry;
use crate::schema::validate_instance;
use maraton_policy::{
    build_audit_record, hash_arguments, verify_approval, ApprovalProvider, AuditRecord, AuditSink,
    CallContext, Decision, DenyAllApprovalProvider, InMemoryApprovalProvider, InMemoryAuditSink,
    PolicyEngine, RiskLevel,
};
use serde_json::Value;
use std::cell::RefCell;
use std::collections::HashSet;
use std::path::Path;
use std::rc::Rc;
use std::sync::Arc;
use uuid::Uuid;

pub struct PrepareCall<'a> {
    pub tool_id: &'a str,
    pub arguments: &'a Value,
    pub granted_permissions: HashSet<String>,
    pub approval_id: Option<String>,
    pub requested_risk_level: Option<String>,
    pub raw_model_text: Option<String>,
    pub policy_scope: Option<HashSet<RiskLevel>>,
}

pub struct ToolGateway {
    registry: ToolRegistry,
    policy: Rc<PolicyEngine>,
    approval_provider: Box<dyn ApprovalProviderMut>,
    audit: Rc<RefCell<InMemoryAuditSink>>,
    executor: ToolExecutor,
    execution_audit: Option<Box<dyn ExecutionAuditStore>>,
    os_runtime: Option<std::sync::Arc<std::sync::Mutex<crate::terminal::TerminalRuntime>>>,
    browser_runtime:
        Option<std::sync::Arc<tokio::sync::Mutex<crate::browser_runtime::BrowserRuntime>>>,
    preview_receipts: RefCell<HashSet<String>>,
}

pub trait ApprovalProviderMut: ApprovalProvider {
    fn consume_mut(&mut self, approval_id: &str);
    fn issue_mut(&mut self, approval: maraton_policy::Approval) -> Result<(), String>;
}

impl ApprovalProviderMut for DenyAllApprovalProvider {
    fn consume_mut(&mut self, approval_id: &str) {
        self.consume(approval_id);
    }

    fn issue_mut(&mut self, _approval: maraton_policy::Approval) -> Result<(), String> {
        Err("onay sağlayıcısı onay üretemez".into())
    }
}

impl ApprovalProviderMut for maraton_policy::InMemoryApprovalProvider {
    fn consume_mut(&mut self, approval_id: &str) {
        self.consume(approval_id);
    }

    fn issue_mut(&mut self, approval: maraton_policy::Approval) -> Result<(), String> {
        self.issue(approval);
        Ok(())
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
            approval_provider: Box::new(InMemoryApprovalProvider::new()),
            audit: Rc::new(RefCell::new(InMemoryAuditSink::new())),
            executor: ToolExecutor::new(),
            execution_audit: None,
            os_runtime: None,
            browser_runtime: None,
            preview_receipts: RefCell::new(HashSet::new()),
        }
    }

    pub fn open_execution_audit(&mut self, root: &Path) -> Result<(), String> {
        let store = SqliteExecutionAuditStore::open(root).map_err(|err| err.0)?;
        self.execution_audit = Some(Box::new(store));
        Ok(())
    }

    pub fn with_execution_audit(mut self, store: Box<dyn ExecutionAuditStore>) -> Self {
        self.execution_audit = Some(store);
        self
    }

    pub fn set_execution_audit(&mut self, store: Box<dyn ExecutionAuditStore>) {
        self.execution_audit = Some(store);
    }

    pub fn register_handler(&mut self, tool_id: &str, handler: Arc<dyn ToolHandler>) {
        self.executor.register_handler(tool_id, handler);
    }

    pub fn set_os_runtime(
        &mut self,
        runtime: std::sync::Arc<std::sync::Mutex<crate::terminal::TerminalRuntime>>,
    ) {
        self.os_runtime = Some(runtime);
    }

    pub fn set_browser_runtime(
        &mut self,
        runtime: std::sync::Arc<tokio::sync::Mutex<crate::browser_runtime::BrowserRuntime>>,
    ) {
        self.browser_runtime = Some(runtime);
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn allow_browser_loopback_for_tests(&self) -> Result<(), String> {
        let Some(runtime) = &self.browser_runtime else {
            return Err("browser runtime yok".into());
        };
        runtime
            .try_lock()
            .map_err(|_| "browser runtime kilitli")?
            .allow_loopback_for_tests();
        Ok(())
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn configure_browser_for_tests(
        &self,
        headless: bool,
        geckodriver: Option<std::path::PathBuf>,
        firefox: Option<std::path::PathBuf>,
    ) -> Result<(), String> {
        let Some(runtime) = &self.browser_runtime else {
            return Err("browser runtime yok".into());
        };
        let mut guard = runtime.try_lock().map_err(|_| "browser runtime kilitli")?;
        guard.set_headless_for_tests(headless);
        if let Some(driver) = geckodriver {
            guard.set_binaries_for_tests(driver, firefox);
        }
        Ok(())
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn browser_firefox_pid_for_tests(&self) -> Result<Option<u32>, String> {
        let Some(runtime) = &self.browser_runtime else {
            return Err("browser runtime yok".into());
        };
        Ok(runtime
            .try_lock()
            .map_err(|_| "browser runtime kilitli")?
            .firefox_pid_for_tests())
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn browser_profile_dir_for_tests(&self) -> Result<std::path::PathBuf, String> {
        let Some(runtime) = &self.browser_runtime else {
            return Err("browser runtime yok".into());
        };
        Ok(runtime
            .try_lock()
            .map_err(|_| "browser runtime kilitli")?
            .profile_dir()
            .to_path_buf())
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn allow_test_executable(
        &self,
        name: &str,
        path: std::path::PathBuf,
    ) -> Result<(), String> {
        let Some(runtime) = &self.os_runtime else {
            return Err("os runtime yok".into());
        };
        runtime
            .lock()
            .expect("runtime")
            .allow_test_executable(name, path);
        Ok(())
    }

    pub fn execution_audit_records(
        &self,
    ) -> Result<Vec<crate::audit_store::ExecutionAuditRecord>, String> {
        match &self.execution_audit {
            Some(store) => store.records().map_err(|err| err.0),
            None => Ok(Vec::new()),
        }
    }

    pub fn issue_command_receipt(
        &self,
        result: &ExecutionResult,
    ) -> Result<CommandExecutionReceipt, String> {
        let records = self.execution_audit_records()?;
        let audit_matched = records.iter().any(|record| {
            record.execution_id == result.execution_id
                && record.task_id == result.task_id
                && record.tool_id == result.tool_id
                && record.handler_invoked
                && record.execution_status == result.status.as_str()
                && record.idempotency_result != "replayed"
        });
        let recorded = self
            .recorded_command_outcome(&result.execution_id)
            .ok_or_else(|| "gerçek komut çıktısı olmadan makbuz üretilemez".to_string())?;
        if let Some(output) = result.output.as_ref() {
            let from_output = outcome_from_output(output)
                .ok_or_else(|| "komut çıktısı makbuz için geçersiz".to_string())?;
            if from_output.stdout != recorded.stdout
                || from_output.stderr != recorded.stderr
                || from_output.exit_code != recorded.exit_code
                || from_output.executable != recorded.executable
                || from_output.timed_out != recorded.timed_out
                || from_output.cancelled != recorded.cancelled
            {
                return Err("çağıran çıktısı gerçek yürütme kaydıyla uyuşmuyor".into());
            }
        }
        CommandExecutionReceipt::issue(result, &recorded, audit_matched)
    }

    fn recorded_command_outcome(
        &self,
        execution_id: &str,
    ) -> Option<crate::terminal::CommandOutcome> {
        self.os_runtime.as_ref().and_then(|runtime| {
            runtime
                .lock()
                .ok()
                .and_then(|guard| guard.recorded_outcome(execution_id))
        })
    }

    pub async fn issue_browser_receipt(
        &self,
        result: &ExecutionResult,
    ) -> Result<BrowserExecutionReceipt, String> {
        if !is_browser_observation_tool(&result.tool_id) {
            return Err("browser makbuzu yalnızca gerçek sayfa gözleminden üretilir".into());
        }
        let records = self.execution_audit_records()?;
        let audit_matched = records.iter().any(|record| {
            record.execution_id == result.execution_id
                && record.task_id == result.task_id
                && record.tool_id == result.tool_id
                && record.handler_invoked
                && record.execution_status == result.status.as_str()
                && record.idempotency_result != "replayed"
                && record.idempotency_result != "retry_blocked"
        });
        let recorded = self
            .recorded_browser_observation(&result.execution_id)
            .await
            .ok_or_else(|| "gerçek browser gözlemi olmadan makbuz üretilemez".to_string())?;
        if let Some(output) = result.output.as_ref() {
            if !observation_matches_output(&recorded, output) {
                return Err("çağıran çıktısı gerçek browser gözlemiyle uyuşmuyor".into());
            }
        }
        BrowserExecutionReceipt::issue(result, &recorded, audit_matched)
    }

    async fn recorded_browser_observation(
        &self,
        execution_id: &str,
    ) -> Option<crate::browser_receipt::BrowserObservation> {
        let runtime = self.browser_runtime.as_ref()?;
        let guard = runtime.lock().await;
        guard.recorded_observation(execution_id)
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

    pub fn issue_approval(
        &mut self,
        tool_id: &str,
        arguments: &Value,
        ttl_seconds: i64,
    ) -> Result<maraton_policy::Approval, String> {
        if ttl_seconds <= 0 {
            return Err("onay süresi pozitif olmalıdır".into());
        }
        let arguments_hash = hash_arguments(arguments).map_err(|err| err.0)?;
        let now = chrono::Utc::now();
        let approval = maraton_policy::Approval {
            tool_id: tool_id.to_string(),
            arguments_hash,
            issued_at: now,
            expires_at: now + chrono::Duration::seconds(ttl_seconds),
            approval_id: format!("appr-{}", Uuid::new_v4().simple()),
            single_use: true,
        };
        self.approval_provider.issue_mut(approval.clone())?;
        Ok(approval)
    }

    pub fn audit_records(&self) -> Vec<AuditRecord> {
        self.audit.borrow().records.clone()
    }

    pub fn registry(&self) -> &ToolRegistry {
        &self.registry
    }

    #[allow(clippy::too_many_arguments)]
    pub fn register_tool(
        &mut self,
        tool_id: &str,
        name: &str,
        description: &str,
        input_schema: serde_json::Value,
        output_schema: serde_json::Value,
        permissions: Vec<String>,
        risk_level: &str,
        timeout_seconds: f64,
        verification_method: &str,
        idempotency_behavior: &str,
        enabled: bool,
    ) -> Result<crate::models::ToolDefinition, String> {
        self.registry
            .register(
                tool_id,
                name,
                description,
                input_schema,
                output_schema,
                permissions,
                risk_level,
                timeout_seconds,
                verification_method,
                idempotency_behavior,
                enabled,
            )
            .map_err(|err| err.0)
    }

    pub(crate) fn registry_mut(&mut self) -> &mut ToolRegistry {
        &mut self.registry
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn registry_mut_for_tests(&mut self) -> &mut ToolRegistry {
        &mut self.registry
    }

    pub fn prepare_call(&mut self, request: PrepareCall<'_>) -> GatewayResult {
        let PrepareCall {
            tool_id,
            arguments,
            granted_permissions,
            approval_id,
            requested_risk_level,
            raw_model_text,
            policy_scope,
        } = request;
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

    /// Ham tool_id/arguments ile ikinci yürütme yolu yoktur. Yürütme yalnızca `invoke_call` ile olur.
    pub fn execute(&self, _tool_id: &str, _arguments: &Value) -> Result<(), String> {
        Err("Gateway dışı veya hazırlıksız yürütme yolu yoktur".into())
    }

    pub async fn invoke_call(
        &mut self,
        request: InvokeRequest,
        cancel: &ExecutionCancel,
    ) -> ExecutionResult {
        let prepared = self.prepare_call(PrepareCall {
            tool_id: &request.tool_id,
            arguments: &request.arguments,
            granted_permissions: request.granted_permissions.clone(),
            approval_id: request.approval_id.clone(),
            requested_risk_level: request.requested_risk_level.clone(),
            raw_model_text: request.raw_model_text.clone(),
            policy_scope: None,
        });
        let tool = self.registry.find(&request.tool_id);
        let risk_level = tool
            .as_ref()
            .map(|item| item.risk_level.as_str().to_string())
            .unwrap_or_default();
        let approval_required = prepared.decision == Decision::RequiresApproval.as_str()
            || prepared.reason == "allowed_with_approval"
            || request.approval_id.is_some();
        let approval_result = if prepared.reason == "allowed_with_approval" {
            "accepted"
        } else if prepared.reason == "approval_invalid" {
            "rejected"
        } else if prepared.decision == Decision::RequiresApproval.as_str() {
            "missing"
        } else {
            "not_required"
        };

        if prepared.status != "prepared" || prepared.decision != Decision::Allow.as_str() {
            let result = denied_execution(
                &request,
                prepared,
                risk_level,
                approval_required,
                approval_result,
            );
            return self.persist_or_fail(result);
        }

        let Some(tool) = tool else {
            let result = denied_execution(
                &request,
                prepared,
                risk_level,
                approval_required,
                approval_result,
            );
            return self.persist_or_fail(result);
        };

        if let Some(denied) = self.deny_if_preview_required(&request, &prepared, &tool, &risk_level)
        {
            return self.persist_or_fail(denied);
        }

        let Some(audit) = self.execution_audit.as_mut() else {
            let mut result = denied_execution(
                &request,
                prepared,
                risk_level,
                approval_required,
                approval_result,
            );
            result.status = ExecutionStatus::AuditFailed;
            result.reason = "audit_store_missing".into();
            result.error_category = Some("audit".into());
            return result;
        };

        let preview_call = is_preview_call(&request.arguments);
        let result = self
            .executor
            .execute_prepared(
                &request,
                prepared,
                &tool,
                audit.as_mut(),
                cancel,
                approval_required,
                approval_result,
            )
            .await;
        if self.tool_requires_preview(&tool) && result.status == ExecutionStatus::Succeeded {
            if let Ok(key) =
                preview_receipt_key(&request.task_id, &request.tool_id, &request.arguments)
            {
                if preview_call {
                    self.preview_receipts.borrow_mut().insert(key);
                } else {
                    self.preview_receipts.borrow_mut().remove(&key);
                }
            }
        }
        if result.status == ExecutionStatus::Succeeded
            && result.execution_performed
            && !preview_call
            && tool.idempotency_behavior == maraton_policy::IdempotencyBehavior::NonIdempotent
        {
            let observation_ids: Vec<String> = self
                .registry
                .registered_ids()
                .into_iter()
                .filter(|tool_id| {
                    self.registry.find(tool_id).is_some_and(|item| {
                        item.idempotency_behavior
                            != maraton_policy::IdempotencyBehavior::NonIdempotent
                    })
                })
                .collect();
            if let Some(audit) = self.execution_audit.as_mut() {
                if audit
                    .invalidate_task_tool_idempotency(&request.task_id, &observation_ids)
                    .is_err()
                {
                    let mut failed = result;
                    failed.status = ExecutionStatus::AuditFailed;
                    failed.reason = "audit_write_failed".into();
                    failed.error_category = Some("audit".into());
                    return failed;
                }
            }
        }
        result
    }

    fn tool_requires_preview(&self, tool: &crate::models::ToolDefinition) -> bool {
        let preview_required = self
            .policy
            .config()
            .risks
            .get(&tool.risk_level)
            .is_some_and(|risk| risk.preview_required);
        preview_required
    }

    fn deny_if_preview_required(
        &self,
        request: &InvokeRequest,
        prepared: &GatewayResult,
        tool: &crate::models::ToolDefinition,
        risk_level: &str,
    ) -> Option<ExecutionResult> {
        if !self.tool_requires_preview(tool) || is_preview_call(&request.arguments) {
            return None;
        }
        let Ok(key) = preview_receipt_key(&request.task_id, &request.tool_id, &request.arguments)
        else {
            let denied = GatewayResult {
                status: "denied".into(),
                tool_id: request.tool_id.clone(),
                decision: Decision::Deny.as_str().into(),
                reason: "preview_required".into(),
                validated_arguments: prepared.validated_arguments.clone(),
                approval_id: prepared.approval_id.clone(),
                execution_performed: false,
            };
            return Some(denied_execution(
                request,
                denied,
                risk_level.to_string(),
                false,
                "not_required",
            ));
        };
        if self.preview_receipts.borrow().contains(&key) {
            return None;
        }
        let denied = GatewayResult {
            status: "denied".into(),
            tool_id: request.tool_id.clone(),
            decision: Decision::Deny.as_str().into(),
            reason: "preview_required".into(),
            validated_arguments: prepared.validated_arguments.clone(),
            approval_id: prepared.approval_id.clone(),
            execution_performed: false,
        };
        Some(denied_execution(
            request,
            denied,
            risk_level.to_string(),
            false,
            "not_required",
        ))
    }

    fn persist_or_fail(&mut self, mut result: ExecutionResult) -> ExecutionResult {
        result.execution_performed = false;
        result.gateway.execution_performed = false;
        if let Some(audit) = self.execution_audit.as_mut() {
            if audit
                .write_record(&record_from_result(&result, &result.reason))
                .is_err()
            {
                result.status = ExecutionStatus::AuditFailed;
                result.reason = "audit_write_failed".into();
                result.error_category = Some("audit".into());
            }
        } else {
            result.status = ExecutionStatus::AuditFailed;
            result.reason = "audit_store_missing".into();
            result.error_category = Some("audit".into());
        }
        result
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

fn is_preview_call(arguments: &Value) -> bool {
    arguments
        .get("preview")
        .and_then(Value::as_bool)
        .unwrap_or(false)
}

fn preview_receipt_key(task_id: &str, tool_id: &str, arguments: &Value) -> Result<String, String> {
    let mut stripped = arguments.clone();
    if let Some(object) = stripped.as_object_mut() {
        object.remove("preview");
    }
    let digest = hash_arguments(&stripped).map_err(|err| err.0)?;
    Ok(format!("{task_id}:{tool_id}:{digest}"))
}

fn denied_execution(
    request: &InvokeRequest,
    prepared: GatewayResult,
    risk_level: String,
    approval_required: bool,
    approval_result: &str,
) -> ExecutionResult {
    ExecutionResult {
        execution_id: format!("ex-{}", Uuid::new_v4().simple()),
        task_id: request.task_id.clone(),
        tool_id: request.tool_id.clone(),
        call_id: request.call_id.clone(),
        status: ExecutionStatus::Denied,
        decision: prepared.decision.clone(),
        reason: prepared.reason.clone(),
        output: None,
        error: Some(prepared.reason.clone()),
        error_category: Some("denied".into()),
        execution_performed: false,
        handler_invoked: false,
        side_effect_state: "none".into(),
        duration_ms: 0,
        idempotency_result: "none".into(),
        approval_required,
        approval_result: approval_result.to_string(),
        risk_level,
        gateway: prepared,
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
