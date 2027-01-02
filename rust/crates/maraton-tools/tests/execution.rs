use maraton_policy::{
    hash_arguments, load_policy_config, Approval, InMemoryApprovalProvider, PolicyConfig,
    PolicyEngine, RiskLevel, RiskPolicy,
};
use maraton_tools::test_handlers::{
    BadOutputHandler, CounterHandler, EchoOkHandler, FailHandler, SideEffectHandler, SleepHandler,
    UncancellableSleepHandler,
};
use maraton_tools::{
    ExecutionAuditRecord, ExecutionAuditStore, ExecutionCancel, ExecutionStatus,
    FailingExecutionAuditStore, InvokeRequest, ReservationAttempt, SqliteExecutionAuditStore,
    StoredIdempotency, ToolGateway, ToolRegistry,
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

struct RegisterTool<'a> {
    tool_id: &'a str,
    risk: &'a str,
    perms: Vec<String>,
    enabled: bool,
    timeout: f64,
    idempotency: &'a str,
    output: serde_json::Value,
}

fn register(registry: &mut ToolRegistry, tool: RegisterTool<'_>) {
    registry
        .register(
            tool.tool_id,
            tool.tool_id,
            "test tool",
            input_schema(),
            tool.output,
            tool.perms,
            tool.risk,
            tool.timeout,
            "none",
            tool.idempotency,
            tool.enabled,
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
        RegisterTool {
            tool_id: "test.echo",
            risk: "observation",
            perms: vec!["observe".into()],
            enabled: true,
            timeout: 2.0,
            idempotency: "idempotent",
            output: output_schema(),
        },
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
async fn idempotent_observation_success_reports_no_side_effect() {
    let root = temp_root("observe-side-effect");
    let mut registry = ToolRegistry::new();
    register(
        &mut registry,
        RegisterTool {
            tool_id: "test.echo",
            risk: "observation",
            perms: vec!["observe".into()],
            enabled: true,
            timeout: 2.0,
            idempotency: "idempotent",
            output: output_schema(),
        },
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
    assert!(result.handler_invoked);
    assert_eq!(
        result.side_effect_state, "none",
        "gözlem aracı yan etki uygulamış gibi görünmemeli: {}",
        result.side_effect_state
    );
    assert!(
        result
            .tool_message()
            .contains("\"side_effect_state\":\"none\""),
        "model görünen gözlem sonucu applied dememeli: {}",
        result.tool_message()
    );
}

#[tokio::test]
async fn non_idempotent_success_reports_applied_side_effect() {
    let root = temp_root("write-side-effect");
    let mut registry = ToolRegistry::new();
    register(
        &mut registry,
        RegisterTool {
            tool_id: "test.effect",
            risk: "observation",
            perms: vec!["observe".into()],
            enabled: true,
            timeout: 2.0,
            idempotency: "non_idempotent",
            output: output_schema(),
        },
    );
    let mut gateway = gateway_for(&root, registry);
    gateway.register_handler("test.effect", Arc::new(EchoOkHandler));
    let result = gateway
        .invoke_call(
            request("task-1", "test.effect", "call-1", json!({"path": "notes"})),
            &ExecutionCancel::new(),
        )
        .await;
    assert_eq!(result.status, ExecutionStatus::Succeeded);
    assert_eq!(result.side_effect_state, "applied");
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
        RegisterTool {
            tool_id: "test.echo",
            risk: "observation",
            perms: vec!["observe".into()],
            enabled: false,
            timeout: 2.0,
            idempotency: "idempotent",
            output: output_schema(),
        },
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
        RegisterTool {
            tool_id: "test.echo",
            risk: "observation",
            perms: vec!["observe".into()],
            enabled: true,
            timeout: 2.0,
            idempotency: "idempotent",
            output: output_schema(),
        },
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
        RegisterTool {
            tool_id: "test.echo",
            risk: "observation",
            perms: vec!["observe".into()],
            enabled: true,
            timeout: 2.0,
            idempotency: "idempotent",
            output: output_schema(),
        },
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
        RegisterTool {
            tool_id: "host.mouse",
            risk: "host_control",
            perms: vec!["host".into()],
            enabled: true,
            timeout: 2.0,
            idempotency: "idempotent",
            output: output_schema(),
        },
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
        RegisterTool {
            tool_id: "test.echo",
            risk: "observation",
            perms: vec!["observe".into()],
            enabled: true,
            timeout: 2.0,
            idempotency: "idempotent",
            output: output_schema(),
        },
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
            preview_required: false,
        },
    );
    let mut registry = ToolRegistry::new();
    register(
        &mut registry,
        RegisterTool {
            tool_id: "project.write",
            risk: "project_change",
            perms: vec!["project".into()],
            enabled: true,
            timeout: 2.0,
            idempotency: "non_idempotent",
            output: output_schema(),
        },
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
        RegisterTool {
            tool_id: "test.echo",
            risk: "observation",
            perms: vec!["observe".into()],
            enabled: true,
            timeout: 0.05,
            idempotency: "idempotent",
            output: output_schema(),
        },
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
        RegisterTool {
            tool_id: "test.echo",
            risk: "observation",
            perms: vec!["observe".into()],
            enabled: true,
            timeout: 2.0,
            idempotency: "idempotent",
            output: output_schema(),
        },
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
        RegisterTool {
            tool_id: "test.echo",
            risk: "observation",
            perms: vec!["observe".into()],
            enabled: true,
            timeout: 2.0,
            idempotency: "idempotent",
            output: output_schema(),
        },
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
        RegisterTool {
            tool_id: "test.echo",
            risk: "observation",
            perms: vec!["observe".into()],
            enabled: true,
            timeout: 2.0,
            idempotency: "idempotent",
            output: output_schema(),
        },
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
        RegisterTool {
            tool_id: "test.counter",
            risk: "observation",
            perms: vec!["observe".into()],
            enabled: true,
            timeout: 2.0,
            idempotency: "idempotent",
            output: counter_output_schema(),
        },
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
        RegisterTool {
            tool_id: "test.effect",
            risk: "observation",
            perms: vec!["observe".into()],
            enabled: true,
            timeout: 2.0,
            idempotency: "non_idempotent",
            output: output_schema(),
        },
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
        RegisterTool {
            tool_id: "test.echo",
            risk: "observation",
            perms: vec!["observe".into()],
            enabled: true,
            timeout: 2.0,
            idempotency: "idempotent",
            output: output_schema(),
        },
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
            RegisterTool {
                tool_id: "test.echo",
                risk: "observation",
                perms: vec!["observe".into()],
                enabled: true,
                timeout: 2.0,
                idempotency: "idempotent",
                output: output_schema(),
            },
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
        RegisterTool {
            tool_id: "test.echo",
            risk: "observation",
            perms: vec!["observe".into()],
            enabled: true,
            timeout: 2.0,
            idempotency: "idempotent",
            output: output_schema(),
        },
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
        RegisterTool {
            tool_id: "test.echo",
            risk: "observation",
            perms: vec!["observe".into()],
            enabled: true,
            timeout: 2.0,
            idempotency: "idempotent",
            output: output_schema(),
        },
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
        RegisterTool {
            tool_id: "test.echo",
            risk: "observation",
            perms: vec!["observe".into()],
            enabled: true,
            timeout: 2.0,
            idempotency: "idempotent",
            output: output_schema(),
        },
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
        RegisterTool {
            tool_id: "test.echo",
            risk: "observation",
            perms: vec!["observe".into()],
            enabled: true,
            timeout: 2.0,
            idempotency: "idempotent",
            output: output_schema(),
        },
    );
    register(
        &mut registry,
        RegisterTool {
            tool_id: "test.other",
            risk: "observation",
            perms: vec!["observe".into()],
            enabled: true,
            timeout: 2.0,
            idempotency: "idempotent",
            output: output_schema(),
        },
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
        RegisterTool {
            tool_id: "test.echo",
            risk: "observation",
            perms: vec!["observe".into()],
            enabled: true,
            timeout: 2.0,
            idempotency: "idempotent",
            output: output_schema(),
        },
    );
    let mut registry_b = ToolRegistry::new();
    register(
        &mut registry_b,
        RegisterTool {
            tool_id: "test.other",
            risk: "observation",
            perms: vec!["observe".into()],
            enabled: true,
            timeout: 2.0,
            idempotency: "idempotent",
            output: output_schema(),
        },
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
        RegisterTool {
            tool_id: "test.counter",
            risk: "observation",
            perms: vec!["observe".into()],
            enabled: true,
            timeout: 2.0,
            idempotency: "idempotent",
            output: counter_output_schema(),
        },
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
        RegisterTool {
            tool_id: "test.counter",
            risk: "observation",
            perms: vec!["observe".into()],
            enabled: true,
            timeout: 2.0,
            idempotency: "conditional",
            output: counter_output_schema(),
        },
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
        RegisterTool {
            tool_id: "test.echo",
            risk: "observation",
            perms: vec!["observe".into()],
            enabled: true,
            timeout: 2.0,
            idempotency: "idempotent",
            output: output_schema(),
        },
    );
    let gateway = gateway_for(&root, registry);
    let err = gateway
        .execute("test.echo", &json!({"path": "readme"}))
        .unwrap_err();
    assert!(err.contains("yürütme yolu yoktur"));
}

fn execution_db(root: &std::path::Path) -> std::path::PathBuf {
    root.join("execution")
        .join("index")
        .join("maraton_execution.sqlite3")
}

fn gateway_on_db(db: &std::path::Path, registry: ToolRegistry) -> ToolGateway {
    let store = SqliteExecutionAuditStore::open_path(db).unwrap();
    ToolGateway::new(
        registry,
        PolicyEngine::new(load_policy_config(None, None).unwrap()),
    )
    .with_execution_audit(Box::new(store))
}

fn counter_registry(idempotency: &str) -> ToolRegistry {
    let mut registry = ToolRegistry::new();
    register(
        &mut registry,
        RegisterTool {
            tool_id: "test.counter",
            risk: "observation",
            perms: vec!["observe".into()],
            enabled: true,
            timeout: 2.0,
            idempotency,
            output: counter_output_schema(),
        },
    );
    registry
}

#[test]
fn two_sqlite_connections_cannot_reserve_same_key() {
    let root = temp_root("reserve-race");
    let db = execution_db(&root);
    let first = SqliteExecutionAuditStore::open_path(&db).unwrap();
    let second = SqliteExecutionAuditStore::open_path(&db).unwrap();
    let key = "task-1:test.counter:abc";
    let barrier = std::sync::Arc::new(std::sync::Barrier::new(2));
    let left_barrier = std::sync::Arc::clone(&barrier);
    let right_barrier = std::sync::Arc::clone(&barrier);
    let left = std::thread::spawn(move || {
        let mut store = first;
        left_barrier.wait();
        store
            .reserve_idempotency(key, "ex-left", "task-1", "test.counter")
            .unwrap()
    });
    let right = std::thread::spawn(move || {
        let mut store = second;
        right_barrier.wait();
        store
            .reserve_idempotency(key, "ex-right", "task-1", "test.counter")
            .unwrap()
    });
    let left = left.join().unwrap();
    let right = right.join().unwrap();
    let acquired = [&left, &right]
        .into_iter()
        .filter(|item| matches!(item, ReservationAttempt::Acquired))
        .count();
    let occupied = [&left, &right]
        .into_iter()
        .filter(|item| matches!(item, ReservationAttempt::Occupied(_)))
        .count();
    assert_eq!(acquired, 1);
    assert_eq!(occupied, 1);
}

#[tokio::test]
async fn concurrent_gateways_do_not_run_handler_twice() {
    let root = temp_root("gw-race");
    let db = execution_db(&root);
    std::fs::create_dir_all(db.parent().unwrap()).unwrap();
    let counter = Arc::new(AtomicUsize::new(0));
    let mut gateway_a = gateway_on_db(&db, counter_registry("idempotent"));
    let mut gateway_b = gateway_on_db(&db, counter_registry("idempotent"));
    gateway_b.register_handler(
        "test.counter",
        Arc::new(CounterHandler {
            counter: Arc::clone(&counter),
        }),
    );
    gateway_a.register_handler(
        "test.counter",
        Arc::new(CounterHandler {
            counter: Arc::clone(&counter),
        }),
    );
    let cancel_a = ExecutionCancel::new();
    let cancel_b = ExecutionCancel::new();
    let (left, right) = tokio::join!(
        gateway_a.invoke_call(
            request(
                "task-1",
                "test.counter",
                "call-a",
                json!({"path": "readme"})
            ),
            &cancel_a,
        ),
        gateway_b.invoke_call(
            request(
                "task-1",
                "test.counter",
                "call-b",
                json!({"path": "readme"})
            ),
            &cancel_b,
        )
    );
    assert_eq!(counter.load(Ordering::SeqCst), 1);
    let statuses = [left.status, right.status];
    assert!(statuses.contains(&ExecutionStatus::Succeeded));
    assert!(left.handler_invoked || right.handler_invoked);
}

#[tokio::test]
async fn uncertain_after_handler_start_blocks_retry() {
    let root = temp_root("uncertain-start");
    let db = execution_db(&root);
    std::fs::create_dir_all(db.parent().unwrap()).unwrap();
    let args = json!({"path": "readme"});
    let key = format!("task-1:test.counter:{}", hash_arguments(&args).unwrap());
    {
        let mut store = SqliteExecutionAuditStore::open_path(&db).unwrap();
        assert!(matches!(
            store
                .reserve_idempotency(&key, "ex-crash", "task-1", "test.counter")
                .unwrap(),
            ReservationAttempt::Acquired
        ));
        store.mark_handler_started(&key, "ex-crash").unwrap();
    }
    let counter = Arc::new(AtomicUsize::new(0));
    let mut gateway = gateway_on_db(&db, counter_registry("idempotent"));
    gateway.register_handler(
        "test.counter",
        Arc::new(CounterHandler {
            counter: Arc::clone(&counter),
        }),
    );
    let result = gateway
        .invoke_call(
            request("task-1", "test.counter", "call-retry", args),
            &ExecutionCancel::new(),
        )
        .await;
    assert_eq!(counter.load(Ordering::SeqCst), 0);
    assert!(!result.handler_invoked);
    assert_eq!(result.idempotency_result, "blocked_uncertain");
}

#[tokio::test]
async fn non_idempotent_crash_uncertainty_blocks_retry() {
    let root = temp_root("non-idem-crash");
    let db = execution_db(&root);
    std::fs::create_dir_all(db.parent().unwrap()).unwrap();
    let args = json!({"path": "readme"});
    let key = format!("task-1:test.effect:{}", hash_arguments(&args).unwrap());
    {
        let mut store = SqliteExecutionAuditStore::open_path(&db).unwrap();
        store
            .reserve_idempotency(&key, "ex-crash", "task-1", "test.effect")
            .unwrap();
        store.mark_handler_started(&key, "ex-crash").unwrap();
    }
    let mut registry = ToolRegistry::new();
    register(
        &mut registry,
        RegisterTool {
            tool_id: "test.effect",
            risk: "observation",
            perms: vec!["observe".into()],
            enabled: true,
            timeout: 2.0,
            idempotency: "non_idempotent",
            output: output_schema(),
        },
    );
    let counter = Arc::new(AtomicUsize::new(0));
    let mut gateway = gateway_on_db(&db, registry);
    gateway.register_handler(
        "test.effect",
        Arc::new(SideEffectHandler {
            counter: Arc::clone(&counter),
            fail_after_effect: false,
        }),
    );
    let result = gateway
        .invoke_call(
            request("task-1", "test.effect", "call-retry", args),
            &ExecutionCancel::new(),
        )
        .await;
    assert_eq!(counter.load(Ordering::SeqCst), 0);
    assert_eq!(result.idempotency_result, "retry_blocked");
    assert!(!result.execution_performed);
}

struct FailFinalAuditStore {
    inner: SqliteExecutionAuditStore,
}

impl ExecutionAuditStore for FailFinalAuditStore {
    fn write_record(
        &mut self,
        record: &ExecutionAuditRecord,
    ) -> Result<(), maraton_tools::ExecutionAuditError> {
        if record.execution_status != "running" && record.execution_status != "reserved" {
            return Err(maraton_tools::ExecutionAuditError(
                "final audit yazımı başarısız".into(),
            ));
        }
        self.inner.write_record(record)
    }

    fn records(&self) -> Result<Vec<ExecutionAuditRecord>, maraton_tools::ExecutionAuditError> {
        self.inner.records()
    }

    fn lookup_idempotency(
        &self,
        key: &str,
    ) -> Result<Option<StoredIdempotency>, maraton_tools::ExecutionAuditError> {
        self.inner.lookup_idempotency(key)
    }

    fn store_idempotency(
        &mut self,
        record: &StoredIdempotency,
    ) -> Result<(), maraton_tools::ExecutionAuditError> {
        self.inner.store_idempotency(record)
    }

    fn reserve_idempotency(
        &mut self,
        key: &str,
        execution_id: &str,
        task_id: &str,
        tool_id: &str,
    ) -> Result<ReservationAttempt, maraton_tools::ExecutionAuditError> {
        self.inner
            .reserve_idempotency(key, execution_id, task_id, tool_id)
    }

    fn mark_handler_started(
        &mut self,
        key: &str,
        execution_id: &str,
    ) -> Result<(), maraton_tools::ExecutionAuditError> {
        self.inner.mark_handler_started(key, execution_id)
    }

    fn complete_idempotency(
        &mut self,
        record: &StoredIdempotency,
    ) -> Result<(), maraton_tools::ExecutionAuditError> {
        self.inner.complete_idempotency(record)
    }

    fn invalidate_task_tool_idempotency(
        &mut self,
        task_id: &str,
        tool_ids: &[String],
    ) -> Result<(), maraton_tools::ExecutionAuditError> {
        self.inner
            .invalidate_task_tool_idempotency(task_id, tool_ids)
    }
}

#[tokio::test]
async fn final_audit_failure_preserves_handler_invoked() {
    let root = temp_root("final-audit");
    let db = execution_db(&root);
    std::fs::create_dir_all(db.parent().unwrap()).unwrap();
    let store = FailFinalAuditStore {
        inner: SqliteExecutionAuditStore::open_path(&db).unwrap(),
    };
    let mut gateway = ToolGateway::new(
        counter_registry("idempotent"),
        PolicyEngine::new(load_policy_config(None, None).unwrap()),
    )
    .with_execution_audit(Box::new(store));
    let counter = Arc::new(AtomicUsize::new(0));
    gateway.register_handler(
        "test.counter",
        Arc::new(CounterHandler {
            counter: Arc::clone(&counter),
        }),
    );
    let result = gateway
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
    assert_eq!(counter.load(Ordering::SeqCst), 1);
    assert_eq!(result.status, ExecutionStatus::AuditFailed);
    assert!(result.handler_invoked);
    assert!(result.execution_performed);
    assert_ne!(result.status, ExecutionStatus::Succeeded);

    let mut retry = gateway_on_db(&db, counter_registry("idempotent"));
    retry.register_handler(
        "test.counter",
        Arc::new(CounterHandler {
            counter: Arc::clone(&counter),
        }),
    );
    let second = retry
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
    assert_eq!(counter.load(Ordering::SeqCst), 1);
    assert!(!second.handler_invoked || second.idempotency_result == "replayed");
}

#[tokio::test]
async fn reservation_failure_does_not_run_handler() {
    let mut gateway = ToolGateway::new(
        counter_registry("idempotent"),
        PolicyEngine::new(load_policy_config(None, None).unwrap()),
    )
    .with_execution_audit(Box::new(FailingExecutionAuditStore));
    let counter = Arc::new(AtomicUsize::new(0));
    gateway.register_handler(
        "test.counter",
        Arc::new(CounterHandler {
            counter: Arc::clone(&counter),
        }),
    );
    let result = gateway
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
    assert_eq!(counter.load(Ordering::SeqCst), 0);
    assert_eq!(result.status, ExecutionStatus::AuditFailed);
    assert!(!result.handler_invoked);
    assert!(!result.execution_performed);
}

#[tokio::test]
async fn successful_idempotent_replay_returns_previous_result() {
    let root = temp_root("replay-safe");
    let mut gateway = gateway_for(&root, counter_registry("idempotent"));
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
    assert_eq!(second.status, ExecutionStatus::Succeeded);
    assert_eq!(second.idempotency_result, "replayed");
    assert_eq!(first.output, second.output);
    assert_eq!(counter.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn different_idempotency_keys_do_not_block() {
    let root = temp_root("keys");
    let mut gateway = gateway_for(&root, counter_registry("idempotent"));
    let counter = Arc::new(AtomicUsize::new(0));
    gateway.register_handler(
        "test.counter",
        Arc::new(CounterHandler {
            counter: Arc::clone(&counter),
        }),
    );
    let first = gateway
        .invoke_call(
            request("task-1", "test.counter", "call-1", json!({"path": "one"})),
            &ExecutionCancel::new(),
        )
        .await;
    let second = gateway
        .invoke_call(
            request("task-1", "test.counter", "call-2", json!({"path": "two"})),
            &ExecutionCancel::new(),
        )
        .await;
    assert_eq!(first.status, ExecutionStatus::Succeeded);
    assert_eq!(second.status, ExecutionStatus::Succeeded);
    assert_eq!(counter.load(Ordering::SeqCst), 2);
}

#[tokio::test]
async fn reservation_and_uncertainty_survive_restart() {
    let root = temp_root("reserve-restart");
    let db = execution_db(&root);
    std::fs::create_dir_all(db.parent().unwrap()).unwrap();
    let args = json!({"path": "readme"});
    let key = format!("task-1:test.counter:{}", hash_arguments(&args).unwrap());
    {
        let mut store = SqliteExecutionAuditStore::open_path(&db).unwrap();
        store
            .reserve_idempotency(&key, "ex-crash", "task-1", "test.counter")
            .unwrap();
        store.mark_handler_started(&key, "ex-crash").unwrap();
    }
    let store = SqliteExecutionAuditStore::open_path(&db).unwrap();
    let stored = store.lookup_idempotency(&key).unwrap().unwrap();
    assert!(stored.handler_invoked);
    assert!(stored.uncertain);
    let counter = Arc::new(AtomicUsize::new(0));
    let mut gateway = gateway_on_db(&db, counter_registry("idempotent"));
    gateway.register_handler(
        "test.counter",
        Arc::new(CounterHandler {
            counter: Arc::clone(&counter),
        }),
    );
    let result = gateway
        .invoke_call(
            request("task-1", "test.counter", "call-retry", args),
            &ExecutionCancel::new(),
        )
        .await;
    assert_eq!(counter.load(Ordering::SeqCst), 0);
    assert_eq!(result.idempotency_result, "blocked_uncertain");
}

#[test]
fn old_schema_migration_preserves_records() {
    let root = temp_root("migrate-v1");
    let db = execution_db(&root);
    std::fs::create_dir_all(db.parent().unwrap()).unwrap();
    {
        let connection = rusqlite::Connection::open(&db).unwrap();
        connection
            .execute_batch(
                r#"
                CREATE TABLE schema_migrations (
                    version INTEGER PRIMARY KEY,
                    applied_at TEXT NOT NULL
                );
                INSERT INTO schema_migrations(version, applied_at) VALUES (1, '2026-01-01T00:00:00Z');
                CREATE TABLE tool_execution_audit (
                    id INTEGER PRIMARY KEY AUTOINCREMENT,
                    execution_id TEXT NOT NULL,
                    task_id TEXT NOT NULL,
                    tool_id TEXT NOT NULL,
                    timestamp TEXT NOT NULL,
                    decision TEXT NOT NULL,
                    risk_level TEXT NOT NULL,
                    approval_required INTEGER NOT NULL,
                    approval_result TEXT NOT NULL,
                    execution_status TEXT NOT NULL,
                    execution_performed INTEGER NOT NULL,
                    duration_ms INTEGER NOT NULL,
                    error_category TEXT NOT NULL,
                    idempotency_result TEXT NOT NULL,
                    reason TEXT NOT NULL
                );
                INSERT INTO tool_execution_audit (
                    execution_id, task_id, tool_id, timestamp, decision, risk_level,
                    approval_required, approval_result, execution_status, execution_performed,
                    duration_ms, error_category, idempotency_result, reason
                ) VALUES (
                    'ex-old', 'task-old', 'test.echo', '2026-01-01T00:00:00Z', 'allow',
                    'observation', 0, 'not_required', 'succeeded', 1, 4, '', 'recorded', 'executed'
                );
                CREATE TABLE tool_execution_idempotency (
                    idempotency_key TEXT PRIMARY KEY,
                    execution_id TEXT NOT NULL,
                    task_id TEXT NOT NULL,
                    tool_id TEXT NOT NULL,
                    status TEXT NOT NULL,
                    result_json TEXT NOT NULL,
                    uncertain INTEGER NOT NULL,
                    side_effect_applied INTEGER NOT NULL
                );
                INSERT INTO tool_execution_idempotency (
                    idempotency_key, execution_id, task_id, tool_id, status, result_json,
                    uncertain, side_effect_applied
                ) VALUES (
                    'task-old:test.echo:hash', 'ex-old', 'task-old', 'test.echo', 'succeeded',
                    '{"execution_id":"ex-old"}', 0, 1
                );
                "#,
            )
            .unwrap();
    }
    let store = SqliteExecutionAuditStore::open_path(&db).unwrap();
    let records = store.records().unwrap();
    assert_eq!(records.len(), 1);
    assert_eq!(records[0].execution_id, "ex-old");
    let stored = store
        .lookup_idempotency("task-old:test.echo:hash")
        .unwrap()
        .unwrap();
    assert_eq!(stored.execution_id, "ex-old");
    assert_eq!(stored.status, ExecutionStatus::Succeeded);
    let version: i64 = rusqlite::Connection::open(&db)
        .unwrap()
        .query_row("SELECT MAX(version) FROM schema_migrations", [], |row| {
            row.get(0)
        })
        .unwrap();
    assert!(version >= 2);
}
