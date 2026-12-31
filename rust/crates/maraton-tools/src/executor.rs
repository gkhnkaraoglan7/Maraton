use crate::audit_store::{record_from_result, ExecutionAuditStore, StoredIdempotency};
use crate::cancel::ExecutionCancel;
use crate::execution::{ExecutionResult, ExecutionStatus, InvokeRequest};
use crate::handler::{CancellationSupport, HandlerContext, HandlerError, ToolHandler};
use crate::models::{GatewayResult, ToolDefinition};
use crate::schema::validate_instance;
use maraton_policy::{hash_arguments, IdempotencyBehavior};
use serde_json::Value;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use uuid::Uuid;

/// Yalnızca Gateway `invoke_call` üzerinden kullanılır. Model veya ham JSON bu yapıya ulaşamaz.
pub(crate) struct ToolExecutor {
    handlers: HashMap<String, Arc<dyn ToolHandler>>,
    inflight: Mutex<HashMap<String, String>>,
}

impl ToolExecutor {
    pub fn new() -> Self {
        Self {
            handlers: HashMap::new(),
            inflight: Mutex::new(HashMap::new()),
        }
    }

    pub fn register_handler(&mut self, tool_id: &str, handler: Arc<dyn ToolHandler>) {
        self.handlers.insert(tool_id.to_string(), handler);
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) async fn execute_prepared(
        &self,
        request: &InvokeRequest,
        prepared: GatewayResult,
        tool: &ToolDefinition,
        audit: &mut dyn ExecutionAuditStore,
        cancel: &ExecutionCancel,
        approval_required: bool,
        approval_result: &str,
    ) -> ExecutionResult {
        let started = Instant::now();
        let execution_id = format!("ex-{}", Uuid::new_v4().simple());
        let mut result = base_result(
            &execution_id,
            request,
            &prepared,
            tool,
            approval_required,
            approval_result,
        );

        if cancel.is_cancelled() {
            result.status = ExecutionStatus::Cancelled;
            result.reason = "execution_cancelled_before_start".into();
            result.error_category = Some("cancelled".into());
            result.duration_ms = started.elapsed().as_millis() as u64;
            return finish_without_success(result, audit, "iptal; handler başlatılmadı");
        }

        let Some(arguments) = prepared.validated_arguments.clone() else {
            result.status = ExecutionStatus::Denied;
            result.reason = "validated_arguments_missing".into();
            result.error_category = Some("denied".into());
            result.duration_ms = started.elapsed().as_millis() as u64;
            return finish_without_success(result, audit, "doğrulanmış argüman yok");
        };

        let idempotency_key = idempotency_key(request, &arguments);
        match apply_idempotency(audit, tool, &idempotency_key, &mut result) {
            IdempotencyDecision::Replay(replayed) => {
                return finish_without_success(replayed, audit, "idempotent tekrar");
            }
            IdempotencyDecision::Refuse(refused) => {
                return finish_without_success(
                    refused,
                    audit,
                    "belirsiz non-idempotent tekrar reddedildi",
                );
            }
            IdempotencyDecision::Proceed => {}
        }

        let Some(handler) = self.handlers.get(&tool.tool_id).cloned() else {
            result.status = ExecutionStatus::Failed;
            result.reason = "handler_missing".into();
            result.error = Some("kayıtlı handler yok".into());
            result.error_category = Some("handler_missing".into());
            result.duration_ms = started.elapsed().as_millis() as u64;
            return finish_without_success(result, audit, "handler yok");
        };

        if let Err(error) = audit.write_record(&record_from_result(
            &{
                let mut start = result.clone();
                start.status = ExecutionStatus::Running;
                start.reason = "execution_started".into();
                start
            },
            "execution_started",
        )) {
            result.status = ExecutionStatus::AuditFailed;
            result.reason = "audit_write_failed".into();
            result.error = Some(error.0);
            result.error_category = Some("audit".into());
            result.execution_performed = false;
            result.duration_ms = started.elapsed().as_millis() as u64;
            return result;
        }

        {
            let mut inflight = self.inflight.lock().expect("inflight");
            inflight.insert(execution_id.clone(), request.task_id.clone());
        }

        let timeout = Duration::from_secs_f64(tool.timeout_seconds.max(0.001));
        let handler_ctx = HandlerContext {
            execution_id: execution_id.clone(),
            task_id: request.task_id.clone(),
            tool_id: tool.tool_id.clone(),
            call_id: request.call_id.clone(),
            arguments: arguments.clone(),
            cancel: cancel.clone(),
        };

        let handler_outcome = run_with_limits(handler, handler_ctx, timeout, cancel).await;
        {
            let mut inflight = self.inflight.lock().expect("inflight");
            inflight.remove(&execution_id);
        }

        match handler_outcome {
            HandlerOutcome::Cancelled => {
                result.status = ExecutionStatus::Cancelled;
                result.reason = "execution_cancelled".into();
                result.error_category = Some("cancelled".into());
                result.execution_performed = false;
            }
            HandlerOutcome::TimedOut => {
                result.status = ExecutionStatus::TimedOut;
                result.reason = "execution_timeout".into();
                result.error = Some("araç zaman aşımına uğradı".into());
                result.error_category = Some("timeout".into());
                result.execution_performed = false;
            }
            HandlerOutcome::Failed(message) => {
                result.status = ExecutionStatus::Failed;
                result.reason = "handler_failed".into();
                result.error = Some(message);
                result.error_category = Some("handler".into());
                result.execution_performed = false;
            }
            HandlerOutcome::Succeeded(output) => {
                if validate_instance(&output, &tool.output_schema, "$").is_err() {
                    result.status = ExecutionStatus::Failed;
                    result.reason = "output_schema_failed".into();
                    result.error = Some("çıktı şeması doğrulanamadı".into());
                    result.error_category = Some("output_schema".into());
                    result.output = Some(output);
                    result.execution_performed = false;
                } else {
                    result.status = ExecutionStatus::Succeeded;
                    result.reason = "executed".into();
                    result.output = Some(output);
                    result.execution_performed = true;
                    result.gateway.execution_performed = true;
                    result.gateway.status = "executed".into();
                }
            }
        }

        result.duration_ms = started.elapsed().as_millis() as u64;
        result.idempotency_result = match tool.idempotency_behavior {
            IdempotencyBehavior::Idempotent => "recorded".into(),
            IdempotencyBehavior::Conditional => "conditional".into(),
            IdempotencyBehavior::NonIdempotent => "non_idempotent".into(),
        };

        let uncertain = matches!(
            result.status,
            ExecutionStatus::TimedOut | ExecutionStatus::Cancelled | ExecutionStatus::AuditFailed
        ) || (result.status == ExecutionStatus::Failed
            && result.error_category.as_deref() == Some("output_schema"));

        let stored = StoredIdempotency {
            key: idempotency_key,
            execution_id: result.execution_id.clone(),
            task_id: result.task_id.clone(),
            tool_id: result.tool_id.clone(),
            status: result.status,
            result_json: redacted_result_json(&result),
            uncertain: uncertain
                || (tool.idempotency_behavior == IdempotencyBehavior::NonIdempotent
                    && result.status != ExecutionStatus::Succeeded
                    && result.status != ExecutionStatus::Denied),
            side_effect_applied: result.execution_performed
                || matches!(
                    result.status,
                    ExecutionStatus::TimedOut | ExecutionStatus::Cancelled
                ),
        };
        if audit.store_idempotency(&stored).is_err() {
            result.status = ExecutionStatus::AuditFailed;
            result.reason = "audit_write_failed".into();
            result.error_category = Some("audit".into());
            result.execution_performed = false;
            result.gateway.execution_performed = false;
        }

        if audit
            .write_record(&record_from_result(&result, &result.reason))
            .is_err()
        {
            result.status = ExecutionStatus::AuditFailed;
            result.reason = "audit_write_failed".into();
            result.error_category = Some("audit".into());
            result.execution_performed = false;
            result.gateway.execution_performed = false;
        }
        result
    }
}

impl Default for ToolExecutor {
    fn default() -> Self {
        Self::new()
    }
}

enum HandlerOutcome {
    Succeeded(Value),
    Failed(String),
    TimedOut,
    Cancelled,
}

enum IdempotencyDecision {
    Proceed,
    Replay(ExecutionResult),
    Refuse(ExecutionResult),
}

async fn run_with_limits(
    handler: Arc<dyn ToolHandler>,
    ctx: HandlerContext,
    timeout: Duration,
    cancel: &ExecutionCancel,
) -> HandlerOutcome {
    match handler.cancellation_support() {
        CancellationSupport::Cooperative => {
            tokio::select! {
                biased;
                _ = cancel.cancelled() => HandlerOutcome::Cancelled,
                outcome = tokio::time::timeout(timeout, handler.run(ctx)) => {
                    match outcome {
                        Ok(Ok(value)) => HandlerOutcome::Succeeded(value),
                        Ok(Err(HandlerError::Cancelled)) => HandlerOutcome::Cancelled,
                        Ok(Err(HandlerError::Failed(message))) => HandlerOutcome::Failed(message),
                        Err(_) => HandlerOutcome::TimedOut,
                    }
                }
            }
        }
        CancellationSupport::Uncancellable => {
            // İptal gelse bile sonuç Cancelled diye raporlanmaz. Timeout ayrı durumdur.
            match tokio::time::timeout(timeout, handler.run(ctx)).await {
                Ok(Ok(value)) => HandlerOutcome::Succeeded(value),
                Ok(Err(HandlerError::Cancelled)) => {
                    HandlerOutcome::Failed("uncancellable handler iptal bildiremez".into())
                }
                Ok(Err(HandlerError::Failed(message))) => HandlerOutcome::Failed(message),
                Err(_) => HandlerOutcome::TimedOut,
            }
        }
    }
}

fn apply_idempotency(
    audit: &dyn ExecutionAuditStore,
    tool: &ToolDefinition,
    key: &str,
    result: &mut ExecutionResult,
) -> IdempotencyDecision {
    let previous = match audit.lookup_idempotency(key) {
        Ok(Some(previous)) => previous,
        Ok(None) => return IdempotencyDecision::Proceed,
        Err(_) => {
            result.status = ExecutionStatus::AuditFailed;
            result.reason = "audit_lookup_failed".into();
            result.error_category = Some("audit".into());
            result.idempotency_result = "lookup_failed".into();
            return IdempotencyDecision::Refuse(result.clone());
        }
    };
    match tool.idempotency_behavior {
        IdempotencyBehavior::Idempotent => {
            if previous.status == ExecutionStatus::Succeeded {
                if let Ok(mut replayed) =
                    serde_json::from_str::<ExecutionResult>(&previous.result_json)
                {
                    replayed.execution_id = result.execution_id.clone();
                    replayed.idempotency_result = "replayed".into();
                    replayed.reason = "idempotent_replay".into();
                    return IdempotencyDecision::Replay(replayed);
                }
            }
            if previous.uncertain {
                result.status = ExecutionStatus::Failed;
                result.reason = "idempotent_uncertain_previous".into();
                result.error_category = Some("idempotency".into());
                result.idempotency_result = "blocked_uncertain".into();
                return IdempotencyDecision::Refuse(result.clone());
            }
            IdempotencyDecision::Proceed
        }
        IdempotencyBehavior::Conditional => {
            if previous.status == ExecutionStatus::Succeeded {
                if let Ok(mut replayed) =
                    serde_json::from_str::<ExecutionResult>(&previous.result_json)
                {
                    replayed.execution_id = result.execution_id.clone();
                    replayed.idempotency_result = "replayed".into();
                    replayed.reason = "conditional_replay".into();
                    return IdempotencyDecision::Replay(replayed);
                }
            }
            if previous.uncertain {
                result.status = ExecutionStatus::Failed;
                result.reason = "conditional_uncertain_previous".into();
                result.error_category = Some("idempotency".into());
                result.idempotency_result = "blocked_uncertain".into();
                return IdempotencyDecision::Refuse(result.clone());
            }
            IdempotencyDecision::Proceed
        }
        IdempotencyBehavior::NonIdempotent => {
            if previous.uncertain || previous.side_effect_applied {
                result.status = if previous.status == ExecutionStatus::Succeeded {
                    ExecutionStatus::Failed
                } else {
                    previous.status
                };
                if previous.status == ExecutionStatus::Succeeded {
                    result.status = ExecutionStatus::Failed;
                    result.reason = "non_idempotent_duplicate_blocked".into();
                } else {
                    result.reason = "non_idempotent_uncertain_no_retry".into();
                }
                result.error_category = Some("idempotency".into());
                result.idempotency_result = "retry_blocked".into();
                result.execution_performed = false;
                return IdempotencyDecision::Refuse(result.clone());
            }
            IdempotencyDecision::Proceed
        }
    }
}

fn idempotency_key(request: &InvokeRequest, arguments: &Value) -> String {
    let args_hash = hash_arguments(arguments).unwrap_or_else(|_| "invalid".into());
    format!("{}:{}:{}", request.task_id, request.tool_id, args_hash)
}

fn redacted_result_json(result: &ExecutionResult) -> String {
    let mut stored = result.clone();
    stored.gateway.validated_arguments = None;
    serde_json::to_string(&stored).unwrap_or_else(|_| "{}".into())
}

fn base_result(
    execution_id: &str,
    request: &InvokeRequest,
    prepared: &GatewayResult,
    tool: &ToolDefinition,
    approval_required: bool,
    approval_result: &str,
) -> ExecutionResult {
    ExecutionResult {
        execution_id: execution_id.to_string(),
        task_id: request.task_id.clone(),
        tool_id: request.tool_id.clone(),
        call_id: request.call_id.clone(),
        status: ExecutionStatus::Pending,
        decision: prepared.decision.clone(),
        reason: prepared.reason.clone(),
        output: None,
        error: None,
        error_category: None,
        execution_performed: false,
        duration_ms: 0,
        idempotency_result: "none".into(),
        approval_required,
        approval_result: approval_result.to_string(),
        risk_level: tool.risk_level.as_str().to_string(),
        gateway: prepared.clone(),
    }
}

fn finish_without_success(
    mut result: ExecutionResult,
    audit: &mut dyn ExecutionAuditStore,
    reason: &str,
) -> ExecutionResult {
    result.execution_performed = false;
    result.gateway.execution_performed = false;
    if audit
        .write_record(&record_from_result(&result, reason))
        .is_err()
    {
        result.status = ExecutionStatus::AuditFailed;
        result.reason = "audit_write_failed".into();
        result.error_category = Some("audit".into());
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audit_store::{ExecutionAuditStore, SqliteExecutionAuditStore};
    use crate::test_handlers::EchoOkHandler;
    use maraton_policy::RiskLevel;
    use serde_json::json;

    fn prepared(tool_id: &str, args: Value) -> GatewayResult {
        GatewayResult {
            status: "prepared".into(),
            tool_id: tool_id.into(),
            decision: "allow".into(),
            reason: "observation_allowed".into(),
            validated_arguments: Some(args),
            approval_id: None,
            execution_performed: false,
        }
    }

    fn tool(tool_id: &str) -> ToolDefinition {
        ToolDefinition {
            tool_id: tool_id.into(),
            name: tool_id.into(),
            description: "test".into(),
            input_schema: json!({"type":"object","properties":{"path":{"type":"string"}},"required":["path"],"additionalProperties":false}),
            output_schema: json!({"type":"object","properties":{"ok":{"type":"boolean"}},"required":["ok"],"additionalProperties":false}),
            permissions: vec!["observe".into()],
            risk_level: RiskLevel::Observation,
            timeout_seconds: 2.0,
            enabled: true,
            verification_method: "none".into(),
            idempotency_behavior: IdempotencyBehavior::Idempotent,
        }
    }

    fn request(task_id: &str, tool_id: &str) -> InvokeRequest {
        InvokeRequest {
            task_id: task_id.into(),
            call_id: Some(format!("call-{task_id}")),
            tool_id: tool_id.into(),
            arguments: json!({"path": "readme"}),
            granted_permissions: Default::default(),
            approval_id: None,
            requested_risk_level: None,
            raw_model_text: None,
        }
    }

    #[tokio::test]
    async fn concurrent_executor_calls_keep_distinct_results() {
        let mut executor = ToolExecutor::new();
        executor.register_handler("test.echo", Arc::new(EchoOkHandler));
        executor.register_handler("test.other", Arc::new(EchoOkHandler));
        let executor = Arc::new(executor);
        let root_a = std::env::temp_dir().join(format!(
            "maraton-exec-conc-a-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let root_b = std::env::temp_dir().join(format!(
            "maraton-exec-conc-b-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let mut audit_a = SqliteExecutionAuditStore::open(&root_a).unwrap();
        let mut audit_b = SqliteExecutionAuditStore::open(&root_b).unwrap();
        let args = json!({"path": "readme"});
        let left_exec = executor.clone();
        let right_exec = executor.clone();
        let left_request = request("task-left", "test.echo");
        let right_request = request("task-right", "test.other");
        let left_prepared = prepared("test.echo", args.clone());
        let right_prepared = prepared("test.other", args.clone());
        let left_tool = tool("test.echo");
        let right_tool = tool("test.other");
        let left_cancel = ExecutionCancel::new();
        let right_cancel = ExecutionCancel::new();
        let (left, right) = tokio::join!(
            left_exec.execute_prepared(
                &left_request,
                left_prepared,
                &left_tool,
                &mut audit_a,
                &left_cancel,
                false,
                "not_required",
            ),
            right_exec.execute_prepared(
                &right_request,
                right_prepared,
                &right_tool,
                &mut audit_b,
                &right_cancel,
                false,
                "not_required",
            )
        );
        assert_ne!(left.execution_id, right.execution_id);
        assert_eq!(left.task_id, "task-left");
        assert_eq!(right.task_id, "task-right");
        assert_eq!(left.tool_id, "test.echo");
        assert_eq!(right.tool_id, "test.other");
        assert_eq!(left.status, ExecutionStatus::Succeeded);
        assert_eq!(right.status, ExecutionStatus::Succeeded);
        assert!(left.gateway.validated_arguments.is_some());
        let stored = audit_a.lookup_idempotency(&idempotency_key(
            &request("task-left", "test.echo"),
            &json!({"path": "readme"}),
        ));
        let stored = stored.unwrap().unwrap();
        assert!(!stored.result_json.contains("readme"));
    }
}
