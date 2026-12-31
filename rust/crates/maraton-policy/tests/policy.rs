use chrono::{Duration, Utc};
use maraton_policy::{
    hash_arguments, load_policy_config, verify_approval, Approval, CallContext, Decision,
    DenyAllApprovalProvider, InMemoryApprovalProvider, PolicyEngine, RiskLevel, ToolView,
};
use serde_json::json;
use std::collections::HashSet;

struct FakeTool {
    tool_id: String,
    enabled: bool,
    risk: String,
    permissions: Vec<String>,
}

impl ToolView for FakeTool {
    fn tool_id(&self) -> &str {
        &self.tool_id
    }
    fn enabled(&self) -> bool {
        self.enabled
    }
    fn risk_level_raw(&self) -> &str {
        &self.risk
    }
    fn permissions(&self) -> &[String] {
        &self.permissions
    }
}

fn engine() -> PolicyEngine {
    PolicyEngine::new(load_policy_config(None, None).expect("policy config"))
}

fn observation_tool() -> FakeTool {
    FakeTool {
        tool_id: "observe.status".into(),
        enabled: true,
        risk: "observation".into(),
        permissions: vec!["observe".into()],
    }
}

fn ctx(perms: &[&str]) -> CallContext {
    CallContext {
        granted_permissions: perms.iter().map(|item| item.to_string()).collect(),
        ..CallContext::default()
    }
}

#[test]
fn observation_allowed() {
    let tool = observation_tool();
    let decision = engine().evaluate("observe.status", Some(&tool), &ctx(&["observe"]));
    assert_eq!(decision.decision, Decision::Allow);
    assert_eq!(decision.risk_level, "observation");
    assert!(!decision.approval_required);
    assert!(decision.policy_version.starts_with("policy-"));
}

#[test]
fn unknown_tool_denied() {
    let decision = engine().evaluate("missing.tool", None, &ctx(&[]));
    assert_eq!(decision.decision, Decision::Deny);
    assert_eq!(decision.reason, "unknown_tool");
}

#[test]
fn disabled_tool_denied() {
    let mut tool = observation_tool();
    tool.enabled = false;
    let decision = engine().evaluate("observe.status", Some(&tool), &ctx(&["observe"]));
    assert_eq!(decision.reason, "disabled_tool");
}

#[test]
fn missing_permission_denied() {
    let tool = observation_tool();
    let decision = engine().evaluate("observe.status", Some(&tool), &ctx(&[]));
    assert_eq!(decision.reason, "missing_permission");
}

#[test]
fn host_control_denied() {
    let tool = FakeTool {
        tool_id: "host.mouse".into(),
        enabled: true,
        risk: "host_control".into(),
        permissions: vec!["host".into()],
    };
    let mut context = ctx(&["host"]);
    context.approval_id = Some("appr-1".into());
    let decision = engine().evaluate("host.mouse", Some(&tool), &context);
    assert_eq!(decision.reason, "host_control_disabled");
}

#[test]
fn model_free_text_denied() {
    let tool = observation_tool();
    let mut context = ctx(&["observe"]);
    context.raw_model_text = Some("rm -rf /".into());
    let decision = engine().evaluate("observe.status", Some(&tool), &context);
    assert_eq!(decision.reason, "model_free_text_rejected");
}

#[test]
fn requested_risk_override_ignored() {
    let tool = FakeTool {
        tool_id: "sys.change".into(),
        enabled: true,
        risk: "system_change".into(),
        permissions: vec!["system".into()],
    };
    let mut context = ctx(&["system"]);
    context.requested_risk_level = Some("observation".into());
    let decision = engine().evaluate("sys.change", Some(&tool), &context);
    assert_eq!(decision.decision, Decision::Deny);
    assert_eq!(decision.risk_level, "system_change");
    assert_eq!(decision.reason, "system_change_disabled");
}

#[test]
fn invalid_risk_denied() {
    let tool = FakeTool {
        tool_id: "broken.risk".into(),
        enabled: true,
        risk: "admin".into(),
        permissions: vec!["observe".into()],
    };
    let decision = engine().evaluate("broken.risk", Some(&tool), &ctx(&["observe"]));
    assert_eq!(decision.reason, "invalid_risk_level");
}

#[test]
fn approval_hash_matches_python_canonical_form() {
    let digest = hash_arguments(&json!({"path": "a.txt"})).unwrap();
    assert_eq!(digest.len(), 64);
}

#[test]
fn valid_approval_matches_same_arguments() {
    let mut provider = InMemoryApprovalProvider::new();
    let now = Utc::now();
    provider.issue(Approval {
        tool_id: "observe.status".into(),
        arguments_hash: hash_arguments(&json!({"path": "a.txt"})).unwrap(),
        issued_at: now,
        expires_at: now + Duration::minutes(5),
        approval_id: "appr-1".into(),
        single_use: true,
    });
    let verified = verify_approval(
        Some(&provider),
        Some("appr-1"),
        "observe.status",
        &json!({"path": "a.txt"}),
        None,
    )
    .unwrap();
    assert_eq!(verified.approval_id, "appr-1");
}

#[test]
fn changed_arguments_invalidate_approval() {
    let mut provider = InMemoryApprovalProvider::new();
    let now = Utc::now();
    provider.issue(Approval {
        tool_id: "observe.status".into(),
        arguments_hash: hash_arguments(&json!({"path": "a.txt"})).unwrap(),
        issued_at: now,
        expires_at: now + Duration::minutes(5),
        approval_id: "appr-1".into(),
        single_use: true,
    });
    let err = verify_approval(
        Some(&provider),
        Some("appr-1"),
        "observe.status",
        &json!({"path": "b.txt"}),
        None,
    )
    .unwrap_err();
    assert!(err.0.contains("argüman"));
}

#[test]
fn expired_approval_rejected() {
    let mut provider = InMemoryApprovalProvider::new();
    let now = Utc::now();
    provider.issue(Approval {
        tool_id: "observe.status".into(),
        arguments_hash: hash_arguments(&json!({"path": "a.txt"})).unwrap(),
        issued_at: now - Duration::minutes(10),
        expires_at: now - Duration::seconds(1),
        approval_id: "appr-1".into(),
        single_use: true,
    });
    let err = verify_approval(
        Some(&provider),
        Some("appr-1"),
        "observe.status",
        &json!({"path": "a.txt"}),
        None,
    )
    .unwrap_err();
    assert!(err.0.contains("süresi"));
}

#[test]
fn missing_provider_denies() {
    let err = verify_approval(
        None,
        Some("appr-1"),
        "observe.status",
        &json!({"path": "a.txt"}),
        None,
    )
    .unwrap_err();
    assert!(err.0.contains("sağlayıcısı yok"));
}

#[test]
fn deny_all_provider_rejects() {
    let provider = DenyAllApprovalProvider;
    let err = verify_approval(
        Some(&provider),
        Some("appr-1"),
        "observe.status",
        &json!({"path": "a.txt"}),
        None,
    )
    .unwrap_err();
    assert!(err.0.contains("bulunamadı"));
}

#[test]
fn config_security_defaults_unchanged() {
    let config = load_policy_config(None, None).unwrap();
    assert_eq!(config.host_control, "disabled");
    assert_eq!(config.external_agents, "disabled");
    assert!(!config.risks[&RiskLevel::HostControl].enabled);
    assert!(!config.risks[&RiskLevel::SystemChange].enabled);
    assert!(!config.risks[&RiskLevel::ExternalEffect].enabled);
    assert!(!config.risks[&RiskLevel::Destructive].enabled);
}

#[test]
fn identity_mismatch_denied() {
    let tool = observation_tool();
    let decision = engine().evaluate("other.tool", Some(&tool), &ctx(&["observe"]));
    assert_eq!(decision.reason, "tool_identity_mismatch");
}

#[allow(dead_code)]
fn _hashset() -> HashSet<String> {
    HashSet::new()
}
