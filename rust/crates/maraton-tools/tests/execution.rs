use maraton_policy::{
    hash_arguments, load_policy_config, Approval, InMemoryApprovalProvider, PolicyConfig,
    PolicyEngine, RiskLevel, RiskPolicy,
};
use maraton_tools::test_handlers::{
    BadOutputHandler, CounterHandler, EchoOkHandler, FailHandler, SideEffectHandler, SleepHandler,
    UncancellableSleepHandler,
};
use maraton_tools::{
    ExecutionCancel, ExecutionStatus, FailingExecutionAuditStore, InvokeRequest,
    SqliteExecutionAuditStore, ToolGateway, ToolRegistry,
};
use serde_json::json;
use std::collections::HashSet;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

fn temp_root(name: &str) -> std::path::PathBuf {
    let root = std::env::temp_dir().join(format!(
        "maraton-exec-{name}-{}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&root).unwrap();
    root
}

fn input_schema() -> serde_json::Value {
    json!({
        "type": "object",
        "properties": {"path": {"type": "string", "minLength": 1}},
        "required": ["path"],
        "additionalProperties": false
    })
}

fn output_schema() -> serde_json::Value {
    json!({
        "type": "object",
        "properties": {"ok": {"type": "boolean"}},
        "required": ["ok"],
        "additionalProperties": false
    })
}

fn counter_output_schema() -> serde_json::Value {
    json!({
        "type": "object",
        "properties": {
            "ok": {"type": "boolean"},
            "count": {"type": "integer"}
        },
        "required": ["ok", "count"],
        "additionalProperties": false
    })
}

fn register(
    registry: &mut ToolRegistry,
    tool_id: &str,
    risk: &str,
    perms: Vec<String>,
    enabled: bool,
    timeout: f64,
    idempotency: &str,
    output: serde_json::Value,
) {
    registry
        .register(
            tool_id,
            tool_id,
            "test tool",
            input_schema(),
            output,
            perms,
            risk,
            timeout,
            "none",
            idempotency,
            enabled,
        )
        .unwrap();
}

fn perms(values: &[&str]) -> HashSet<String> {
    values.iter().map(|item| item.to_string()).collect()
}

fn request(task_id: &str, tool_id: &str, call_id: &str, args: serde_json::Value) -> InvokeRequest {
    InvokeRequest {
        task_id: task_id.into(),
        call_id: Some(call_id.into()),
        tool_id: tool_id.into(),
        arguments: args,
        granted_permissions: perms(&["observe"]),
        approval_id: None,
        requested_risk_level: None,
        raw_model_text: None,
    }
}

fn gateway_for(root: &std::path::Path, registry: ToolRegistry) -> ToolGateway {
    let mut gateway = ToolGateway::new(
        registry,
        PolicyEngine::new(load_policy_config(None, None).unwrap()),
    );
    gateway.open_execution_audit(root).unwrap();
    gateway
}

#[tokio::test]
async fn registered_enabled_safe_tool_executes() {
    let root = temp_root("ok");
    let mut registry = ToolRegistry::new();
    register(
        &mut registry,
        "test.echo",
        "observation",
        vec!["observe".into()],
        true,
        2.0,
        "idempotent",
        output_schema(),
    );
    let mut gateway = gateway_for(&root, registry);
    gateway.register_handler("test.echo", Arc::new(EchoOkHandler));
    let result = gateway
        .invoke_call(
            request("task-1", "test.echo", "call-1", json!({"path": "readme"})),
            &ExecutionCancel::new(),
        )
        .await;
    assert_eq!(result.status, ExecutionStatus::Succeeded);
    assert!(result.execution_performed);
    assert_eq!(result.output, Some(json!({"ok": true})));
}

#[tokio::test]
async fn unknown_tool_is_not_executed() {
    let root = temp_root("unknown");
    let mut gateway = gateway_for(&root, ToolRegistry::new());
    gateway.register_handler("missing.tool", Arc::new(EchoOkHandler));
    let result = gateway
        .invoke_call(
            request("task-1", "missing.tool", "call-1", json!({"path": "x"})),
            &ExecutionCancel::new(),
        )
        .await;
    assert_eq!(result.status, ExecutionStatus::Denied);
    assert_eq!(result.reason, "unknown_tool");
    assert!(!result.execution_performed);
}

#[tokio::test]
async fn disabled_tool_is_not_executed() {
    let root = temp_root("disabled");
    let mut registry = ToolRegistry::new();
    register(
        &mut registry,
        "test.echo",
        "observation",
        vec!["observe".into()],
        false,
        2.0,
        "idempotent",
        output_schema(),
    );
    let mut gateway = gateway_for(&root, registry);
    gateway.register_handler("test.echo", Arc::new(EchoOkHandler));
    let result = gateway
        .invoke_call(
            request("task-1", "test.echo", "call-1", json!({"path": "readme"})),
            &ExecutionCancel::new(),
        )
        .await;
    assert_eq!(result.status, ExecutionStatus::Denied);
    assert_eq!(result.reason, "disabled_tool");
    assert!(!result.execution_performed);
}

#[tokio::test]
async fn invalid_input_schema_is_denied() {
    let root = temp_root("schema");
    let mut registry = ToolRegistry::new();
    register(
        &mut registry,
        "test.echo",
        "observation",
        vec!["observe".into()],
        true,
        2.0,
        "idempotent",
        output_schema(),
    );
    let mut gateway = gateway_for(&root, registry);
    gateway.register_handler("test.echo", Arc::new(EchoOkHandler));
    let result = gateway
        .invoke_call(
            request(
                "task-1",
                "test.echo",
                "call-1",
                json!({"path": "readme", "extra": "no"}),
            ),
            &ExecutionCancel::new(),
        )
        .await;
    assert_eq!(result.status, ExecutionStatus::Denied);
    assert_eq!(result.reason, "schema_validation_failed");
    assert!(!result.execution_performed);
}

#[tokio::test]
async fn invalid_output_schema_fails_execution() {
    let root = temp_root("bad-out");
    let mut registry = ToolRegistry::new();
    register(
        &mut registry,
        "test.echo",
        "observation",
        vec!["observe".into()],
        true,
        2.0,
        "idempotent",
        output_schema(),
    );
    let mut gateway = gateway_for(&root, registry);
    gateway.register_handler("test.echo", Arc::new(BadOutputHandler));
    let result = gateway
        .invoke_call(
            request("task-1", "test.echo", "call-1", json!({"path": "readme"})),
            &ExecutionCancel::new(),
        )
        .await;
    assert_eq!(result.status, ExecutionStatus::Failed);
    assert_eq!(result.reason, "output_schema_failed");
    assert!(!result.execution_performed);
}

#[tokio::test]
async fn policy_deny_never_reaches_executor_handler() {
    let root = temp_root("host");
    let mut registry = ToolRegistry::new();
    register(
        &mut registry,
        "host.mouse",
        "host_control",
        vec!["host".into()],
        true,
        2.0,
        "idempotent",
        output_schema(),
    );
    let mut gateway = gateway_for(&root, registry);
    let counter = Arc::new(AtomicUsize::new(0));
    gateway.register_handler(
        "host.mouse",
        Arc::new(CounterHandler {
            counter: Arc::clone(&counter),
        }),
    );
    let mut req = request("task-1", "host.mouse", "call-1", json!({"path": "screen"}));
    req.granted_permissions = perms(&["host"]);
    let result = gateway.invoke_call(req, &ExecutionCancel::new()).await;
    assert_eq!(result.status, ExecutionStatus::Denied);
    assert_eq!(result.reason, "host_control_disabled");
    assert!(!result.execution_performed);
    assert_eq!(counter.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn missing_permission_blocks_execution() {
    let root = temp_root("perm");
    let mut registry = ToolRegistry::new();
    register(
        &mut registry,
        "test.echo",
        "observation",
        vec!["observe".into()],
        true,
        2.0,
        "idempotent",
        output_schema(),
    );
    let mut gateway = gateway_for(&root, registry);
    gateway.register_handler("test.echo", Arc::new(EchoOkHandler));
    let mut req = request("task-1", "test.echo", "call-1", json!({"path": "readme"}));
    req.granted_permissions = HashSet::new();
    let result = gateway.invoke_call(req, &ExecutionCancel::new()).await;
    assert_eq!(result.status, ExecutionStatus::Denied);
    assert_eq!(result.reason, "missing_permission");
    assert!(!result.execution_performed);
}

fn approval_gateway(root: &std::path::Path) -> (ToolGateway, InMemoryApprovalProvider) {
    let now = chrono::Utc::now();
    approval_gateway_with(
        root,
        Approval {
            tool_id: "project.write".into(),
            arguments_hash: hash_arguments(&json!({"path": "notes"})).unwrap(),
            issued_at: now,
            expires_at: now + chrono::Duration::seconds(60),
            approval_id: "appr-1".into(),
            single_use: true,
        },
    )
}

fn approval_gateway_with(
    root: &std::path::Path,
    approval: Approval,
) -> (ToolGateway, InMemoryApprovalProvider) {
    let mut config: PolicyConfig = load_policy_config(None, None).unwrap();
    config.risks.insert(
        RiskLevel::ProjectChange,
        RiskPolicy {
            level: RiskLevel::ProjectChange,
            approval_required: true,
            enabled: true,
            preview_required: true,
        },
    );
    let mut registry = ToolRegistry::new();
    register(
        &mut registry,
        "project.write",
        "project_change",
        vec!["project".into()],
        true,
        2.0,
        "non_idempotent",
        output_schema(),
    );
    let mut provider = InMemoryApprovalProvider::new();
    provider.issue(approval);
    let mut gateway =
        ToolGateway::new(registry, PolicyEngine::new(config)).with_in_memory_approvals(provider);
    gateway.open_execution_audit(root).unwrap();
    gateway.register_handler("project.write", Arc::new(EchoOkHandler));
    (gateway, InMemoryApprovalProvider::new())
}

#[tokio::test]
async fn approval_required_call_does_not_run_without_approval() {
    let root = temp_root("need-appr");
    let (mut gateway, _) = approval_gateway(&root);
    let mut req = request(
        "task-1",
        "project.write",
        "call-1",
        json!({"path": "notes"}),
    );
    req.granted_permissions = perms(&["project"]);
    let result = gateway.invoke_call(req, &ExecutionCancel::new()).await;
    assert_eq!(result.status, ExecutionStatus::Denied);
    assert_eq!(result.gateway.decision, "requires_approval");
    assert!(!result.execution_performed);
}

#[tokio::test]
async fn invalid_approval_is_rejected() {
    let root = temp_root("bad-appr");
    let (mut gateway, _) = approval_gateway(&root);
    let mut req = request(
        "task-1",
        "project.write",
        "call-1",
        json!({"path": "notes"}),
    );
    req.granted_permissions = perms(&["project"]);
    req.approval_id = Some("missing".into());
    let result = gateway.invoke_call(req, &ExecutionCancel::new()).await;
    assert_eq!(result.status, ExecutionStatus::Denied);
    assert_eq!(result.reason, "approval_invalid");
    assert!(!result.execution_performed);
}

#[tokio::test]
async fn single_use_approval_cannot_be_reused() {
    let root = temp_root("reuse-appr");
    let (mut gateway, _) = approval_gateway(&root);
    let mut first = request(
        "task-1",
        "project.write",
        "call-1",
        json!({"path": "notes"}),
    );
    first.granted_permissions = perms(&["project"]);
    first.approval_id = Some("appr-1".into());
    let allowed = gateway.invoke_call(first, &ExecutionCancel::new()).await;
    assert_eq!(allowed.status, ExecutionStatus::Succeeded);
    let mut second = request(
        "task-1",
        "project.write",
        "call-2",
        json!({"path": "notes"}),
    );
    second.granted_permissions = perms(&["project"]);
    second.approval_id = Some("appr-1".into());
    let reused = gateway.invoke_call(second, &ExecutionCancel::new()).await;
    assert_eq!(reused.status, ExecutionStatus::Denied);
    assert_eq!(reused.reason, "approval_invalid");
    assert!(!reused.execution_performed);
}

#[tokio::test]
async fn timeout_produces_timed_out_status() {
    let root = temp_root("timeout");
    let mut registry = ToolRegistry::new();
    register(
        &mut registry,
        "test.echo",
        "observation",
        vec!["observe".into()],
        true,
        0.05,
        "idempotent",
        output_schema(),
    );
    let mut gateway = gateway_for(&root, registry);
    gateway.register_handler("test.echo", Arc::new(SleepHandler { delay_ms: 400 }));
    let result = gateway
        .invoke_call(
            request("task-1", "test.echo", "call-1", json!({"path": "readme"})),
            &ExecutionCancel::new(),
        )
        .await;
    assert_eq!(result.status, ExecutionStatus::TimedOut);
    assert_eq!(result.reason, "execution_timeout");
    assert!(!result.execution_performed);
}

#[tokio::test]
async fn cancellation_produces_cancelled_status() {
    let root = temp_root("cancel");
    let mut registry = ToolRegistry::new();
    register(
        &mut registry,
        "test.echo",
        "observation",
        vec!["observe".into()],
        true,
        2.0,
        "idempotent",
        output_schema(),
    );
    let mut gateway = gateway_for(&root, registry);
    gateway.register_handler("test.echo", Arc::new(SleepHandler { delay_ms: 400 }));
    let cancel = ExecutionCancel::new();
    let cancel_clone = cancel.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(30)).await;
        cancel_clone.cancel();
    });
    let result = gateway
        .invoke_call(
            request("task-1", "test.echo", "call-1", json!({"path": "readme"})),
            &cancel,
        )
        .await;
    assert_eq!(result.status, ExecutionStatus::Cancelled);
    assert!(!result.execution_performed);
}

#[tokio::test]
async fn uncancellable_handler_is_not_reported_as_cancelled() {
    let root = temp_root("uncancel");
    let mut registry = ToolRegistry::new();
    register(
        &mut registry,
        "test.echo",
        "observation",
        vec!["observe".into()],
        true,
        2.0,
        "idempotent",
        output_schema(),
    );
    let mut gateway = gateway_for(&root, registry);
    gateway.register_handler(
        "test.echo",
        Arc::new(UncancellableSleepHandler { delay_ms: 80 }),
    );
    let cancel = ExecutionCancel::new();
    let cancel_clone = cancel.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(20)).await;
        cancel_clone.cancel();
    });
    let result = gateway
        .invoke_call(
            request("task-1", "test.echo", "call-1", json!({"path": "readme"})),
            &cancel,
        )
        .await;
    assert_ne!(result.status, ExecutionStatus::Cancelled);
    assert_eq!(result.status, ExecutionStatus::Succeeded);
}

#[tokio::test]
async fn handler_error_is_structured_failure() {
    let root = temp_root("handler-fail");
    let mut registry = ToolRegistry::new();
    register(
        &mut registry,
        "test.echo",
        "observation",
        vec!["observe".into()],
        true,
        2.0,
        "idempotent",
        output_schema(),
    );
    let mut gateway = gateway_for(&root, registry);
    gateway.register_handler("test.echo", Arc::new(FailHandler));
    let result = gateway
        .invoke_call(
            request("task-1", "test.echo", "call-1", json!({"path": "readme"})),
            &ExecutionCancel::new(),
        )
        .await;
    assert_eq!(result.status, ExecutionStatus::Failed);
    assert_eq!(result.error_category.as_deref(), Some("handler"));
    assert!(!result.execution_performed);
}

#[tokio::test]
async fn idempotent_replay_does_not_repeat_side_effect() {
    let root = temp_root("idem");
    let mut registry = ToolRegistry::new();
    register(
        &mut registry,
        "test.counter",
        "observation",
        vec!["observe".into()],
        true,
        2.0,
        "idempotent",
        counter_output_schema(),
    );
    let mut gateway = gateway_for(&root, registry);
    let counter = Arc::new(AtomicUsize::new(0));
    gateway.register_handler(
        "test.counter",
        Arc::new(CounterHandler {
            counter: Arc::clone(&counter),
        }),
    );
    let first = gateway
        .invoke_call(
            request(
                "task-1",
                "test.counter",
                "call-1",
                json!({"path": "readme"}),
            ),
            &ExecutionCancel::new(),
        )
        .await;
    let second = gateway
        .invoke_call(
            request(
                "task-1",
                "test.counter",
                "call-1",
                json!({"path": "readme"}),
            ),
            &ExecutionCancel::new(),
        )
        .await;
    assert_eq!(first.status, ExecutionStatus::Succeeded);
    assert_eq!(second.status, ExecutionStatus::Succeeded);
    assert_eq!(second.idempotency_result, "replayed");
    assert_eq!(counter.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn non_idempotent_uncertain_result_is_not_retried() {
    let root = temp_root("non-idem");
    let mut registry = ToolRegistry::new();
    register(
        &mut registry,
        "test.effect",
        "observation",
        vec!["observe".into()],
        true,
        2.0,
        "non_idempotent",
        output_schema(),
    );
    let mut gateway = gateway_for(&root, registry);
    let counter = Arc::new(AtomicUsize::new(0));
    gateway.register_handler(
        "test.effect",
        Arc::new(SideEffectHandler {
            counter: Arc::clone(&counter),
            fail_after_effect: true,
        }),
    );
    let first = gateway
        .invoke_call(
            request("task-1", "test.effect", "call-1", json!({"path": "readme"})),
            &ExecutionCancel::new(),
        )
        .await;
    let second = gateway
        .invoke_call(
            request("task-1", "test.effect", "call-1", json!({"path": "readme"})),
            &ExecutionCancel::new(),
        )
        .await;
    assert_eq!(first.status, ExecutionStatus::Failed);
    assert_eq!(second.idempotency_result, "retry_blocked");
    assert!(!second.execution_performed);
    assert_eq!(counter.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn successful_output_is_schema_validated() {
    let root = temp_root("out-ok");
    let mut registry = ToolRegistry::new();
    register(
        &mut registry,
        "test.echo",
        "observation",
        vec!["observe".into()],
        true,
        2.0,
        "idempotent",
        output_schema(),
    );
    let mut gateway = gateway_for(&root, registry);
    gateway.register_handler("test.echo", Arc::new(EchoOkHandler));
    let result = gateway
        .invoke_call(
            request("task-1", "test.echo", "call-1", json!({"path": "readme"})),
            &ExecutionCancel::new(),
        )
        .await;
    assert_eq!(result.status, ExecutionStatus::Succeeded);
    maraton_tools::validate_instance(result.output.as_ref().unwrap(), &output_schema(), "$")
        .unwrap();
}

#[tokio::test]
async fn audit_records_survive_restart() {
    let root = temp_root("audit-restart");
    {
        let mut registry = ToolRegistry::new();
        register(
            &mut registry,
            "test.echo",
            "observation",
            vec!["observe".into()],
            true,
            2.0,
            "idempotent",
            output_schema(),
        );
        let mut gateway = gateway_for(&root, registry);
        gateway.register_handler("test.echo", Arc::new(EchoOkHandler));
        let result = gateway
            .invoke_call(
                request("task-1", "test.echo", "call-1", json!({"path": "readme"})),
                &ExecutionCancel::new(),
            )
            .await;
        assert_eq!(result.status, ExecutionStatus::Succeeded);
    }
    let store = SqliteExecutionAuditStore::open(&root).unwrap();
    let records = maraton_tools::ExecutionAuditStore::records(&store).unwrap();
    assert!(records.iter().any(|item| {
        item.task_id == "task-1"
            && item.tool_id == "test.echo"
            && item.execution_status == "succeeded"
            && item.execution_performed
    }));
    assert!(!records.iter().any(|item| item.reason.contains("readme")));
}

#[tokio::test]
async fn audit_write_failure_cannot_report_success() {
    let mut registry = ToolRegistry::new();
    register(
        &mut registry,
        "test.echo",
        "observation",
        vec!["observe".into()],
        true,
        2.0,
        "idempotent",
        output_schema(),
    );
    let mut gateway = ToolGateway::new(
        registry,
        PolicyEngine::new(load_policy_config(None, None).unwrap()),
    )
    .with_execution_audit(Box::new(FailingExecutionAuditStore));
    gateway.register_handler("test.echo", Arc::new(EchoOkHandler));
    let result = gateway
        .invoke_call(
            request("task-1", "test.echo", "call-1", json!({"path": "readme"})),
            &ExecutionCancel::new(),
        )
        .await;
    assert_eq!(result.status, ExecutionStatus::AuditFailed);
    assert!(!result.execution_performed);
}

#[tokio::test]
async fn raw_model_arguments_cannot_bypass_policy() {
    let root = temp_root("raw");
    let mut registry = ToolRegistry::new();
    register(
        &mut registry,
        "test.echo",
        "observation",
        vec!["observe".into()],
        true,
        2.0,
        "idempotent",
        output_schema(),
    );
    let mut gateway = gateway_for(&root, registry);
    gateway.register_handler("test.echo", Arc::new(EchoOkHandler));
    let mut req = request("task-1", "test.echo", "call-1", json!({"path": "readme"}));
    req.raw_model_text = Some("rm -rf /".into());
    req.requested_risk_level = Some("observation".into());
    let result = gateway.invoke_call(req, &ExecutionCancel::new()).await;
    assert_eq!(result.status, ExecutionStatus::Denied);
    assert_eq!(result.reason, "model_free_text_rejected");
    assert!(!result.execution_performed);
    assert!(gateway
        .execute("test.echo", &json!({"path": "readme"}))
        .is_err());
}

#[tokio::test]
async fn cancelled_token_cannot_start_execution() {
    let root = temp_root("pre-cancel");
    let mut registry = ToolRegistry::new();
    register(
        &mut registry,
        "test.echo",
        "observation",
        vec!["observe".into()],
        true,
        2.0,
        "idempotent",
        output_schema(),
    );
    let mut gateway = gateway_for(&root, registry);
    let counter = Arc::new(AtomicUsize::new(0));
    gateway.register_handler(
        "test.echo",
        Arc::new(CounterHandler {
            counter: Arc::clone(&counter),
        }),
    );
    let cancel = ExecutionCancel::new();
    cancel.cancel();
    let result = gateway
        .invoke_call(
            request("task-1", "test.echo", "call-1", json!({"path": "readme"})),
            &cancel,
        )
        .await;
    assert_eq!(result.status, ExecutionStatus::Cancelled);
    assert!(!result.execution_performed);
    assert_eq!(counter.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn parallel_execution_results_do_not_mix() {
    let root = temp_root("parallel");
    let mut registry = ToolRegistry::new();
    register(
        &mut registry,
        "test.echo",
        "observation",
        vec!["observe".into()],
        true,
        2.0,
        "idempotent",
        output_schema(),
    );
    register(
        &mut registry,
        "test.other",
        "observation",
        vec!["observe".into()],
        true,
        2.0,
        "idempotent",
        output_schema(),
    );
    let mut gateway = gateway_for(&root, registry);
    gateway.register_handler("test.echo", Arc::new(EchoOkHandler));
    gateway.register_handler("test.other", Arc::new(EchoOkHandler));
    let first = gateway
        .invoke_call(
            request("task-a", "test.echo", "call-a", json!({"path": "a"})),
            &ExecutionCancel::new(),
        )
        .await;
    let second = gateway
        .invoke_call(
            request("task-b", "test.other", "call-b", json!({"path": "b"})),
            &ExecutionCancel::new(),
        )
        .await;
    assert_ne!(first.execution_id, second.execution_id);
    assert_eq!(first.task_id, "task-a");
    assert_eq!(second.task_id, "task-b");
    assert_eq!(first.tool_id, "test.echo");
    assert_eq!(second.tool_id, "test.other");
    assert_eq!(first.status, ExecutionStatus::Succeeded);
    assert_eq!(second.status, ExecutionStatus::Succeeded);

    let root_a = temp_root("parallel-a");
    let root_b = temp_root("parallel-b");
    let mut registry_a = ToolRegistry::new();
    register(
        &mut registry_a,
        "test.echo",
        "observation",
        vec!["observe".into()],
        true,
        2.0,
        "idempotent",
        output_schema(),
    );
    let mut registry_b = ToolRegistry::new();
    register(
        &mut registry_b,
        "test.other",
        "observation",
        vec!["observe".into()],
        true,
        2.0,
        "idempotent",
        output_schema(),
    );
    let mut gateway_a = gateway_for(&root_a, registry_a);
    let mut gateway_b = gateway_for(&root_b, registry_b);
    gateway_a.register_handler("test.echo", Arc::new(EchoOkHandler));
    gateway_b.register_handler("test.other", Arc::new(EchoOkHandler));
    let left_cancel = ExecutionCancel::new();
    let right_cancel = ExecutionCancel::new();
    let (left, right) = tokio::join!(
        gateway_a.invoke_call(
            request(
                "task-left",
                "test.echo",
                "call-left",
                json!({"path": "left"})
            ),
            &left_cancel,
        ),
        gateway_b.invoke_call(
            request(
                "task-right",
                "test.other",
                "call-right",
                json!({"path": "right"})
            ),
            &right_cancel,
        )
    );
    assert_ne!(left.execution_id, right.execution_id);
    assert_eq!(left.task_id, "task-left");
    assert_eq!(right.task_id, "task-right");
    assert_eq!(left.status, ExecutionStatus::Succeeded);
    assert_eq!(right.status, ExecutionStatus::Succeeded);
}

#[tokio::test]
async fn expired_approval_is_rejected() {
    let root = temp_root("expired-appr");
    let (mut gateway, _) = approval_gateway_with(
        &root,
        Approval {
            tool_id: "project.write".into(),
            arguments_hash: hash_arguments(&json!({"path": "notes"})).unwrap(),
            issued_at: chrono::Utc::now() - chrono::Duration::seconds(120),
            expires_at: chrono::Utc::now() - chrono::Duration::seconds(1),
            approval_id: "appr-expired".into(),
            single_use: true,
        },
    );
    let mut req = request(
        "task-1",
        "project.write",
        "call-1",
        json!({"path": "notes"}),
    );
    req.granted_permissions = perms(&["project"]);
    req.approval_id = Some("appr-expired".into());
    let result = gateway.invoke_call(req, &ExecutionCancel::new()).await;
    assert_eq!(result.status, ExecutionStatus::Denied);
    assert_eq!(result.reason, "approval_invalid");
    assert!(!result.execution_performed);
}

#[tokio::test]
async fn approval_for_other_arguments_is_rejected() {
    let root = temp_root("args-appr");
    let (mut gateway, _) = approval_gateway(&root);
    let mut req = request(
        "task-1",
        "project.write",
        "call-1",
        json!({"path": "other"}),
    );
    req.granted_permissions = perms(&["project"]);
    req.approval_id = Some("appr-1".into());
    let result = gateway.invoke_call(req, &ExecutionCancel::new()).await;
    assert_eq!(result.status, ExecutionStatus::Denied);
    assert_eq!(result.reason, "approval_invalid");
    assert!(!result.execution_performed);
}

#[tokio::test]
async fn idempotent_retry_with_new_call_id_does_not_repeat_side_effect() {
    let root = temp_root("idem-call");
    let mut registry = ToolRegistry::new();
    register(
        &mut registry,
        "test.counter",
        "observation",
        vec!["observe".into()],
        true,
        2.0,
        "idempotent",
        counter_output_schema(),
    );
    let mut gateway = gateway_for(&root, registry);
    let counter = Arc::new(AtomicUsize::new(0));
    gateway.register_handler(
        "test.counter",
        Arc::new(CounterHandler {
            counter: Arc::clone(&counter),
        }),
    );
    let first = gateway
        .invoke_call(
            request(
                "task-1",
                "test.counter",
                "call-1",
                json!({"path": "readme"}),
            ),
            &ExecutionCancel::new(),
        )
        .await;
    let second = gateway
        .invoke_call(
            request(
                "task-1",
                "test.counter",
                "call-2",
                json!({"path": "readme"}),
            ),
            &ExecutionCancel::new(),
        )
        .await;
    assert_eq!(first.status, ExecutionStatus::Succeeded);
    assert_eq!(second.idempotency_result, "replayed");
    assert_eq!(counter.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn conditional_safe_retry_does_not_repeat_side_effect() {
    let root = temp_root("conditional");
    let mut registry = ToolRegistry::new();
    register(
        &mut registry,
        "test.counter",
        "observation",
        vec!["observe".into()],
        true,
        2.0,
        "conditional",
        counter_output_schema(),
    );
    let mut gateway = gateway_for(&root, registry);
    let counter = Arc::new(AtomicUsize::new(0));
    gateway.register_handler(
        "test.counter",
        Arc::new(CounterHandler {
            counter: Arc::clone(&counter),
        }),
    );
    let first = gateway
        .invoke_call(
            request(
                "task-1",
                "test.counter",
                "call-1",
                json!({"path": "readme"}),
            ),
            &ExecutionCancel::new(),
        )
        .await;
    let second = gateway
        .invoke_call(
            request(
                "task-1",
                "test.counter",
                "call-2",
                json!({"path": "readme"}),
            ),
            &ExecutionCancel::new(),
        )
        .await;
    assert_eq!(first.status, ExecutionStatus::Succeeded);
    assert_eq!(second.idempotency_result, "replayed");
    assert_eq!(counter.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn raw_execute_path_stays_closed() {
    let root = temp_root("closed-exec");
    let mut registry = ToolRegistry::new();
    register(
        &mut registry,
        "test.echo",
        "observation",
        vec!["observe".into()],
        true,
        2.0,
        "idempotent",
        output_schema(),
    );
    let gateway = gateway_for(&root, registry);
    let err = gateway
        .execute("test.echo", &json!({"path": "readme"}))
        .unwrap_err();
    assert!(err.contains("yürütme yolu yoktur"));
}
