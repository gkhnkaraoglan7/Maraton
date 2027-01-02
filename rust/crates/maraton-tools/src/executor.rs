use crate::audit_store::{
    record_from_result, retryable_precondition_error, ExecutionAuditStore, ReservationAttempt,
    StoredIdempotency,
};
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
        match audit.reserve_idempotency(
            &idempotency_key,
            &execution_id,
            &request.task_id,
            &request.tool_id,
        ) {
            Ok(ReservationAttempt::Acquired) => {
                result.idempotency_result = "reserved".into();
            }
            Ok(ReservationAttempt::Occupied(previous)) => {
                return occupied_result(previous, tool, &mut result, audit);
            }
            Err(error) => {
                result.status = ExecutionStatus::AuditFailed;
                result.reason = "audit_reservation_failed".into();
                result.error = Some(error.0);
                result.error_category = Some("audit".into());
                result.idempotency_result = "reservation_failed".into();
                result.duration_ms = started.elapsed().as_millis() as u64;
                return finish_without_success(result, audit, "audit rezervasyonu başarısız");
            }
        }

        let Some(handler) = self.handlers.get(&tool.tool_id).cloned() else {
            result.status = ExecutionStatus::Failed;
            result.reason = "handler_missing".into();
            result.error = Some("kayıtlı handler yok".into());
            result.error_category = Some("handler_missing".into());
            result.duration_ms = started.elapsed().as_millis() as u64;
            let _ = complete_reservation(
                audit,
                &idempotency_key,
                &result,
                "completed",
                false,
                "none",
                false,
            );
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
            result.duration_ms = started.elapsed().as_millis() as u64;
            let _ = complete_reservation(
                audit,
                &idempotency_key,
                &result,
                "completed",
                false,
                "none",
                false,
            );
            return result;
        }

        if let Err(error) = audit.mark_handler_started(&idempotency_key, &execution_id) {
            result.status = ExecutionStatus::AuditFailed;
            result.reason = "audit_write_failed".into();
            result.error = Some(error.0);
            result.error_category = Some("audit".into());
            result.duration_ms = started.elapsed().as_millis() as u64;
            let _ = complete_reservation(
                audit,
                &idempotency_key,
                &result,
                "completed",
                false,
                "none",
                false,
            );
            return result;
        }

        result.handler_invoked = true;
        result.side_effect_state = "possible".into();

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
                result.side_effect_state = "unknown".into();
            }
            HandlerOutcome::TimedOut => {
                result.status = ExecutionStatus::TimedOut;
                result.reason = "execution_timeout".into();
                result.error = Some("araç zaman aşımına uğradı".into());
                result.error_category = Some("timeout".into());
                result.execution_performed = false;
                result.side_effect_state = "unknown".into();
            }
            HandlerOutcome::Failed(message) => {
                result.status = ExecutionStatus::Failed;
                result.reason = "handler_failed".into();
                result.error = Some(message.clone());
                result.error_category = Some(if message.starts_with("uncertain:") {
                    "termination_uncertain".into()
                } else {
                    "handler".into()
                });
                result.execution_performed = false;
                result.side_effect_state = "possible".into();
            }
            HandlerOutcome::Succeeded(output) => {
                if validate_instance(&output, &tool.output_schema, "$").is_err() {
                    result.status = ExecutionStatus::Failed;
                    result.reason = "output_schema_failed".into();
                    result.error = Some("çıktı şeması doğrulanamadı".into());
                    result.error_category = Some("output_schema".into());
                    result.output = Some(output);
                    result.execution_performed = false;
                    result.side_effect_state = "possible".into();
                } else {
                    result.status = ExecutionStatus::Succeeded;
                    result.reason = "executed".into();
                    result.output = Some(output);
                    result.execution_performed = true;
                    result.gateway.execution_performed = true;
                    result.gateway.status = "executed".into();
                    result.side_effect_state =
                        if tool.idempotency_behavior == IdempotencyBehavior::Idempotent {
                            "none".into()
                        } else {
                            "applied".into()
                        };
                }
            }
        }

        result.duration_ms = started.elapsed().as_millis() as u64;
        result.idempotency_result = match tool.idempotency_behavior {
            IdempotencyBehavior::Idempotent => "recorded".into(),
            IdempotencyBehavior::Conditional => "conditional".into(),
            IdempotencyBehavior::NonIdempotent => "non_idempotent".into(),
        };

        let definite_precondition_failure = result.status == ExecutionStatus::Failed
            && retryable_precondition_error(result.error.as_deref());
        let uncertain = matches!(
            result.status,
            ExecutionStatus::TimedOut | ExecutionStatus::Cancelled
        ) || (result.status == ExecutionStatus::Failed
            && result.error_category.as_deref() == Some("output_schema"));

        if complete_reservation(
            audit,
            &idempotency_key,
            &result,
            if uncertain { "uncertain" } else { "completed" },
            result.handler_invoked,
            &result.side_effect_state,
            uncertain
                || (!definite_precondition_failure
                    && tool.idempotency_behavior == IdempotencyBehavior::NonIdempotent
                    && result.status != ExecutionStatus::Succeeded),
        )
        .is_err()
        {
            result.status = ExecutionStatus::AuditFailed;
            result.reason = "audit_write_failed".into();
            result.error_category = Some("audit".into());
            result.side_effect_state = if result.handler_invoked {
                "unknown".into()
            } else {
                result.side_effect_state.clone()
            };
        }

        if audit
            .write_record(&record_from_result(&result, &result.reason))
            .is_err()
        {
            result.status = ExecutionStatus::AuditFailed;
            result.reason = "audit_write_failed".into();
            result.error_category = Some("audit".into());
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
                        Ok(Err(HandlerError::TimedOut)) => HandlerOutcome::TimedOut,
                        Ok(Err(HandlerError::Uncertain(message))) => {
                            HandlerOutcome::Failed(format!("uncertain:{message}"))
                        }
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
                Ok(Err(HandlerError::TimedOut)) => HandlerOutcome::TimedOut,
                Ok(Err(HandlerError::Uncertain(message))) => {
                    HandlerOutcome::Failed(format!("uncertain:{message}"))
                }
                Ok(Err(HandlerError::Failed(message))) => HandlerOutcome::Failed(message),
                Err(_) => HandlerOutcome::TimedOut,
            }
        }
    }
}

fn occupied_result(
    previous: StoredIdempotency,
    tool: &ToolDefinition,
    result: &mut ExecutionResult,
    audit: &mut dyn ExecutionAuditStore,
) -> ExecutionResult {
    match apply_occupied(previous, tool, result) {
        IdempotencyDecision::Replay(replayed) => {
            finish_without_success(replayed, audit, "idempotent tekrar")
        }
        IdempotencyDecision::Refuse(refused) => {
            finish_without_success(refused, audit, "idempotency tekrarı reddedildi")
        }
    }
}

fn apply_occupied(
    previous: StoredIdempotency,
    tool: &ToolDefinition,
    result: &mut ExecutionResult,
) -> IdempotencyDecision {
    let preview_replay = previous_preview_succeeded(&previous);
    match if preview_replay {
        IdempotencyBehavior::Idempotent
    } else {
        tool.idempotency_behavior
    } {
        IdempotencyBehavior::Idempotent | IdempotencyBehavior::Conditional => {
            let replayable = !previous.uncertain
                && matches!(
                    previous.status,
                    ExecutionStatus::Succeeded | ExecutionStatus::Failed
                );
            if replayable {
                if let Ok(mut replayed) =
                    serde_json::from_str::<ExecutionResult>(&previous.result_json)
                {
                    replayed.execution_id = result.execution_id.clone();
                    replayed.idempotency_result = "replayed".into();
                    replayed.reason =
                        if tool.idempotency_behavior == IdempotencyBehavior::Conditional {
                            "conditional_replay".into()
                        } else {
                            "idempotent_replay".into()
                        };
                    replayed.handler_invoked = false;
                    return IdempotencyDecision::Replay(replayed);
                }
            }
            result.status = ExecutionStatus::Failed;
            result.reason = if previous.blocks_retry() {
                "idempotent_uncertain_previous".into()
            } else {
                "idempotent_previous_incomplete".into()
            };
            result.error_category = Some("idempotency".into());
            result.idempotency_result = "blocked_uncertain".into();
            IdempotencyDecision::Refuse(result.clone())
        }
        IdempotencyBehavior::NonIdempotent => {
            result.status = if previous.status == ExecutionStatus::Succeeded {
                ExecutionStatus::Failed
            } else if previous.blocks_retry() {
                previous.status
            } else {
                ExecutionStatus::Failed
            };
            result.reason = if previous.status == ExecutionStatus::Succeeded {
                "non_idempotent_duplicate_blocked".into()
            } else {
                "non_idempotent_uncertain_no_retry".into()
            };
            result.error_category = Some("idempotency".into());
            result.idempotency_result = "retry_blocked".into();
            result.execution_performed = false;
            result.handler_invoked = false;
            IdempotencyDecision::Refuse(result.clone())
        }
    }
}

fn complete_reservation(
    audit: &mut dyn ExecutionAuditStore,
    key: &str,
    result: &ExecutionResult,
    reservation_state: &str,
    handler_invoked: bool,
    side_effect_state: &str,
    uncertain: bool,
) -> Result<(), crate::audit_store::ExecutionAuditError> {
    audit.complete_idempotency(&StoredIdempotency {
        key: key.to_string(),
        execution_id: result.execution_id.clone(),
        task_id: result.task_id.clone(),
        tool_id: result.tool_id.clone(),
        status: result.status,
        result_json: redacted_result_json(result),
        uncertain,
        side_effect_applied: result.execution_performed
            || matches!(
                result.status,
                ExecutionStatus::TimedOut | ExecutionStatus::Cancelled
            )
            || handler_invoked,
        reservation_state: reservation_state.to_string(),
        handler_invoked,
        side_effect_state: side_effect_state.to_string(),
    })
}

fn previous_preview_succeeded(previous: &StoredIdempotency) -> bool {
    if previous.status != ExecutionStatus::Succeeded || previous.uncertain {
        return false;
    }
    serde_json::from_str::<ExecutionResult>(&previous.result_json)
        .ok()
        .and_then(|result| result.output)
        .and_then(|output| output.get("preview").and_then(Value::as_bool))
        == Some(true)
}

fn idempotency_key(request: &InvokeRequest, arguments: &Value) -> String {
    let args_hash = hash_arguments(arguments).unwrap_or_else(|_| "invalid".into());
    format!("{}:{}:{}", request.task_id, request.tool_id, args_hash)
}

fn redacted_result_json(result: &ExecutionResult) -> String {
    let mut stored = result.clone();
    stored.gateway.validated_arguments = None;
    if let Some(output) = stored.output.as_mut() {
        redact_output(output);
    }
    serde_json::to_string(&stored).unwrap_or_else(|_| "{}".into())
}

fn redact_output(output: &mut Value) {
    if let Some(object) = output.as_object_mut() {
        for key in ["stdout", "stderr", "content", "detail"] {
            if let Some(Value::String(text)) = object.get_mut(key) {
                *text = crate::os_scope::redact_secrets(text);
            }
        }
    }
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
        handler_invoked: false,
        side_effect_state: "none".into(),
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
    if !result.handler_invoked {
        result.execution_performed = false;
        result.gateway.execution_performed = false;
    }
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
