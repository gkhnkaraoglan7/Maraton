use maraton_policy::{load_policy_config, PolicyConfig, PolicyEngine, RiskLevel, RiskPolicy};
use maraton_tools::{
    validate_instance, validate_schema_definition, PrepareCall, ToolGateway, ToolRegistry,
};
use serde_json::json;
use std::collections::HashSet;

fn object_schema() -> serde_json::Value {
    json!({
        "type": "object",
        "properties": {
            "path": {"type": "string", "minLength": 1, "maxLength": 64},
            "limit": {"type": "integer", "minimum": 1, "maximum": 10}
        },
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

fn register(
    registry: &mut ToolRegistry,
    tool_id: &str,
    risk: &str,
    perms: Vec<String>,
    enabled: bool,
) {
    registry
        .register(
            tool_id,
            tool_id,
            "test tool",
            object_schema(),
            output_schema(),
            perms,
            risk,
            5.0,
            "none",
            "idempotent",
            enabled,
        )
        .unwrap();
}

fn gateway_with(registry: ToolRegistry) -> ToolGateway {
    ToolGateway::new(
        registry,
        PolicyEngine::new(load_policy_config(None, None).unwrap()),
    )
}

fn perms(values: &[&str]) -> HashSet<String> {
    values.iter().map(|item| item.to_string()).collect()
}

#[test]
fn schema_subset_matches_python() {
    let schema = json!({
        "type": "object",
        "properties": {
            "name": {"type": "string", "minLength": 2, "maxLength": 5, "enum": ["ab", "abcd"]},
            "count": {"type": "integer", "minimum": 1, "maximum": 3},
            "flags": {"type": "array", "items": {"type": "boolean"}},
            "nested": {
                "type": "object",
                "properties": {"ok": {"type": "boolean"}},
                "required": ["ok"],
                "additionalProperties": false
            }
        },
        "required": ["name", "count"],
        "additionalProperties": false
    });
    validate_instance(
        &json!({"name": "abcd", "count": 2, "flags": [true, false], "nested": {"ok": true}}),
        &schema,
        "$",
    )
    .unwrap();
    assert!(validate_instance(&json!({"count": 1}), &schema, "$").is_err());
    assert!(validate_instance(
        &json!({"name": "abcd", "count": 1, "extra": 1}),
        &schema,
        "$"
    )
    .is_err());
    assert!(validate_instance(&json!({"name": 12, "count": 1}), &schema, "$").is_err());
    assert!(validate_instance(&json!({"name": "abcd", "count": true}), &schema, "$").is_err());
    assert!(validate_schema_definition(&json!({"type": "string", "pattern": "^a$"}), "$").is_err());
    assert!(validate_schema_definition(
        &json!({"type": "string", "description": "Dosyanın tam metni"}),
        "$"
    )
    .is_ok());
    assert!(validate_schema_definition(&json!({"type": "string", "description": 1}), "$").is_err());
}

#[test]
fn duplicate_and_default_disabled() {
    let mut registry = ToolRegistry::new();
    register(
        &mut registry,
        "observe.status",
        "observation",
        vec!["observe".into()],
        false,
    );
    assert!(registry
        .register(
            "observe.status",
            "x",
            "x",
            object_schema(),
            output_schema(),
            vec!["observe".into()],
            "observation",
            3.0,
            "none",
            "idempotent",
            false,
        )
        .is_err());
    assert!(!registry.get("observe.status").unwrap().enabled);
    assert!(registry.replace_from_model().is_err());
    assert!(registry.add_from_model().is_err());
}

#[test]
fn gateway_observation_allow_without_execution() {
    let mut registry = ToolRegistry::new();
    register(
        &mut registry,
        "observe.status",
        "observation",
        vec!["observe".into()],
        true,
    );
    let mut gateway = gateway_with(registry);
    let result = gateway.prepare_call(PrepareCall {
        tool_id: "observe.status",
        arguments: &json!({"path": "readme"}),
        granted_permissions: perms(&["observe"]),
        approval_id: None,
        requested_risk_level: None,
        raw_model_text: None,
        policy_scope: None,
    });
    assert!(!result.execution_performed);
    assert_eq!(result.decision, "allow");
    assert_eq!(result.status, "prepared");
    assert!(gateway
        .execute("observe.status", &json!({"path": "readme"}))
        .is_err());
}

#[test]
fn gateway_unknown_disabled_permission_host_and_schema() {
    let mut empty = gateway_with(ToolRegistry::new());
    let unknown = empty.prepare_call(PrepareCall {
        tool_id: "no.such",
        arguments: &json!({"path": "x"}),
        granted_permissions: perms(&[]),
        approval_id: None,
        requested_risk_level: None,
        raw_model_text: None,
        policy_scope: None,
    });
    assert_eq!(unknown.reason, "unknown_tool");
    assert!(!unknown.execution_performed);

    let mut registry = ToolRegistry::new();
    register(
        &mut registry,
        "observe.status",
        "observation",
        vec!["observe".into()],
        false,
    );
    let mut gateway = gateway_with(registry);
    let disabled = gateway.prepare_call(PrepareCall {
        tool_id: "observe.status",
        arguments: &json!({"path": "readme"}),
        granted_permissions: perms(&["observe"]),
        approval_id: None,
        requested_risk_level: None,
        raw_model_text: None,
        policy_scope: None,
    });
    assert_eq!(disabled.reason, "disabled_tool");

    let mut registry = ToolRegistry::new();
    register(
        &mut registry,
        "observe.status",
        "observation",
        vec!["observe".into()],
        true,
    );
    let mut gateway = gateway_with(registry);
    let missing = gateway.prepare_call(PrepareCall {
        tool_id: "observe.status",
        arguments: &json!({"path": "readme"}),
        granted_permissions: perms(&[]),
        approval_id: None,
        requested_risk_level: None,
        raw_model_text: None,
        policy_scope: None,
    });
    assert_eq!(missing.reason, "missing_permission");
    let bad_args = gateway.prepare_call(PrepareCall {
        tool_id: "observe.status",
        arguments: &json!("{'path': 'x'}"),
        granted_permissions: perms(&["observe"]),
        approval_id: None,
        requested_risk_level: None,
        raw_model_text: None,
        policy_scope: None,
    });
    assert_eq!(bad_args.reason, "invalid_arguments");
    let extra = gateway.prepare_call(PrepareCall {
        tool_id: "observe.status",
        arguments: &json!({"path": "readme", "token": "secret-value"}),
        granted_permissions: perms(&["observe"]),
        approval_id: None,
        requested_risk_level: None,
        raw_model_text: None,
        policy_scope: None,
    });
    assert_eq!(extra.reason, "schema_validation_failed");

    let mut registry = ToolRegistry::new();
    register(
        &mut registry,
        "host.mouse",
        "host_control",
        vec!["host".into()],
        true,
    );
    let mut gateway = gateway_with(registry);
    let host = gateway.prepare_call(PrepareCall {
        tool_id: "host.mouse",
        arguments: &json!({"path": "screen"}),
        granted_permissions: perms(&["host"]),
        approval_id: Some("appr-1".into()),
        requested_risk_level: None,
        raw_model_text: None,
        policy_scope: None,
    });
    assert_eq!(host.reason, "host_control_disabled");
    assert!(!host.execution_performed);
}

#[test]
fn discovery_hides_denied_tools_and_is_not_permission() {
    let mut registry = ToolRegistry::new();
    register(
        &mut registry,
        "observe.status",
        "observation",
        vec!["observe".into()],
        true,
    );
    register(
        &mut registry,
        "host.mouse",
        "host_control",
        vec!["host".into()],
        true,
    );
    let mut gateway = gateway_with(registry);
    let views = gateway.list_tools_for_model(perms(&["observe", "host"]), None);
    let ids: HashSet<_> = views.iter().map(|view| view.tool_id.clone()).collect();
    assert_eq!(ids, HashSet::from(["observe.status".to_string()]));
    let denied = gateway.prepare_call(PrepareCall {
        tool_id: "observe.status",
        arguments: &json!({"path": "notes"}),
        granted_permissions: perms(&[]),
        approval_id: None,
        requested_risk_level: None,
        raw_model_text: None,
        policy_scope: None,
    });
    assert_eq!(denied.reason, "missing_permission");
}

#[test]
fn model_risk_override_has_no_effect() {
    let mut registry = ToolRegistry::new();
    register(
        &mut registry,
        "sys.change",
        "system_change",
        vec!["system".into()],
        true,
    );
    let mut gateway = gateway_with(registry);
    let result = gateway.prepare_call(PrepareCall {
        tool_id: "sys.change",
        arguments: &json!({"path": "x"}),
        granted_permissions: perms(&["system"]),
        approval_id: None,
        requested_risk_level: Some("observation".into()),
        raw_model_text: None,
        policy_scope: None,
    });
    assert_eq!(result.reason, "system_change_disabled");
}

#[test]
fn approval_gate_with_in_memory_policy_copy() {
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
    );
    let mut provider = maraton_policy::InMemoryApprovalProvider::new();
    let now = chrono::Utc::now();
    provider.issue(maraton_policy::Approval {
        tool_id: "project.write".into(),
        arguments_hash: maraton_policy::hash_arguments(&json!({"path": "notes"})).unwrap(),
        issued_at: now,
        expires_at: now + chrono::Duration::seconds(60),
        approval_id: "appr-1".into(),
        single_use: true,
    });
    let mut gateway =
        ToolGateway::new(registry, PolicyEngine::new(config)).with_in_memory_approvals(provider);
    let required = gateway.prepare_call(PrepareCall {
        tool_id: "project.write",
        arguments: &json!({"path": "notes"}),
        granted_permissions: perms(&["project"]),
        approval_id: None,
        requested_risk_level: None,
        raw_model_text: None,
        policy_scope: None,
    });
    assert_eq!(required.decision, "requires_approval");
    let allowed = gateway.prepare_call(PrepareCall {
        tool_id: "project.write",
        arguments: &json!({"path": "notes"}),
        granted_permissions: perms(&["project"]),
        approval_id: Some("appr-1".into()),
        requested_risk_level: None,
        raw_model_text: None,
        policy_scope: None,
    });
    assert_eq!(allowed.decision, "allow");
    assert!(!allowed.execution_performed);
    let reused = gateway.prepare_call(PrepareCall {
        tool_id: "project.write",
        arguments: &json!({"path": "notes"}),
        granted_permissions: perms(&["project"]),
        approval_id: Some("appr-1".into()),
        requested_risk_level: None,
        raw_model_text: None,
        policy_scope: None,
    });
    assert_eq!(reused.reason, "approval_invalid");
}

#[test]
fn invalid_risk_rejected_at_registration() {
    let mut registry = ToolRegistry::new();
    let err = registry
        .register(
            "bad.risk",
            "bad",
            "bad",
            object_schema(),
            output_schema(),
            vec!["observe".into()],
            "admin",
            1.0,
            "none",
            "idempotent",
            false,
        )
        .unwrap_err();
    assert!(err.0.contains("risk_level"));
}
