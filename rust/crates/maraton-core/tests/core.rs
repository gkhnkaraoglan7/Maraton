use maraton_core::MaratonCore;
use maraton_model::{CancellationToken, ChatMessage, ChatRequest, ModelError};
use maraton_verification::{UnimplementedVerifier, VerificationRequest, Verifier};

#[tokio::test]
async fn core_opens_without_execution_or_model() {
    let root = std::env::temp_dir().join(format!(
        "maraton-core-{}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let core = MaratonCore::open_disconnected(&root).unwrap();
    assert!(core.execution_enabled());
    let err = maraton_model::ModelClient::chat(
        core.model(),
        &ChatRequest {
            messages: vec![ChatMessage::user("x")],
            model: None,
            tools: vec![],
            tool_choice: None,
            temperature: None,
            max_tokens: None,
            timeout_ms: 10,
            stream: false,
            enable_thinking: None,
        },
        &CancellationToken::default(),
    )
    .await
    .unwrap_err();
    assert_eq!(err, ModelError::NotConnected);
    let verify = UnimplementedVerifier
        .verify(&VerificationRequest {
            task_id: "t1".into(),
            expected_result: "ok".into(),
            actual_result: "ok".into(),
            evidence_ids: vec![],
            rules: vec![],
        })
        .unwrap_err();
    assert_eq!(
        verify,
        maraton_verification::VerificationError::NotImplemented
    );
}

#[test]
fn core_injects_configured_client_without_execution() {
    let root = std::env::temp_dir().join("maraton-core-di");
    let mut core = MaratonCore::open_configured_with_roots(&root, &root.join("memory")).unwrap();
    assert!(core.execution_enabled());
    assert_eq!(core.model().provider_status().kind, "llama-cpp");
    assert_eq!(core.model().provider_status().model, "Qwen3.5-9B");
    core.gateway
        .registry_mut_for_tests()
        .register(
            "observe.status",
            "observe.status",
            "status",
            serde_json::json!({"type":"object","properties":{"path":{"type":"string"}},"required":["path"],"additionalProperties":false}),
            serde_json::json!({"type":"object","properties":{"ok":{"type":"boolean"}},"required":["ok"],"additionalProperties":false}),
            vec!["observe".into()],
            "observation",
            5.0,
            "none",
            "idempotent",
            true,
        )
        .unwrap();
    let catalog = core.model_tool_catalog(std::collections::HashSet::from(["observe".into()]));
    assert!(catalog
        .iter()
        .any(|item| item["function"]["name"] == "observe.status"));
    assert!(catalog
        .iter()
        .any(|item| item["function"]["name"] == "terminal.run"));
    let hidden = core.model_tool_catalog(std::collections::HashSet::new());
    assert!(hidden.is_empty());
    assert!(core
        .set_model(Box::new(maraton_model::DisconnectedModelClient))
        .is_err());
    assert_eq!(core.model().provider_status().kind, "llama-cpp");
    assert_eq!(core.model().provider_status().model, "Qwen3.5-9B");
    assert!(core
        .gateway
        .execute("observe.status", &serde_json::json!({}))
        .is_err());
}

#[test]
fn test_injection_cannot_replace_production_qwen_client() {
    let root = std::env::temp_dir().join("maraton-core-prod-lock");
    let mut production =
        MaratonCore::open_configured_with_roots(&root, &root.join("memory-prod")).unwrap();
    assert!(production
        .set_model(Box::new(maraton_model::DisconnectedModelClient))
        .is_err());
    assert_eq!(production.model().provider_status().model, "Qwen3.5-9B");

    let mut injected = MaratonCore::open_with_model(
        &root,
        Box::new(maraton_model::DisconnectedModelClient),
        4096,
    )
    .unwrap();
    assert_eq!(injected.model().provider_status().kind, "disconnected");
    injected
        .set_model(Box::new(maraton_model::DisconnectedModelClient))
        .unwrap();
    assert_eq!(production.model().provider_status().kind, "llama-cpp");
    assert_eq!(production.model().provider_status().model, "Qwen3.5-9B");
}

#[test]
fn core_and_gateway_share_one_policy_engine() {
    let root = std::env::temp_dir().join("maraton-core-policy");
    let core = MaratonCore::open_configured_with_roots(&root, &root.join("memory")).unwrap();
    assert!(core.shares_policy_with_gateway());
    assert_eq!(core.policy.version(), core.gateway.policy().version());
}

#[test]
fn core_validates_tool_calls_and_does_not_execute() {
    let root = std::env::temp_dir().join("maraton-core-tools");
    let mut core = MaratonCore::open_disconnected(&root).unwrap();
    core.gateway
        .registry_mut_for_tests()
        .register(
            "observe.status",
            "observe.status",
            "status",
            serde_json::json!({"type":"object","properties":{"path":{"type":"string"}},"required":["path"],"additionalProperties":false}),
            serde_json::json!({"type":"object","properties":{"ok":{"type":"boolean"}},"required":["ok"],"additionalProperties":false}),
            vec!["observe".into()],
            "observation",
            5.0,
            "none",
            "idempotent",
            true,
        )
        .unwrap();
    let response = maraton_model::ChatResponse {
        content: None,
        reasoning_content: None,
        tool_calls: vec![maraton_model::ToolCallRequest {
            call_id: "call-1".into(),
            tool_id: "observe.status".into(),
            arguments: serde_json::json!({"path": "readme"}),
        }],
        finish_reason: Some("tool_calls".into()),
        usage: None,
        model: Some("mock".into()),
        request_id: Some("req".into()),
    };
    let validated = core
        .parse_model_tool_calls(
            &response,
            std::collections::HashSet::from(["observe".into()]),
        )
        .unwrap();
    let results = core.prepare_validated_calls(
        &validated,
        std::collections::HashSet::from(["observe".into()]),
    );
    assert_eq!(results.len(), 1);
    assert!(!results[0].execution_performed);
    assert!(core
        .gateway
        .execute("observe.status", &serde_json::json!({"path":"readme"}))
        .is_err());

    let unknown = maraton_model::ChatResponse {
        content: None,
        reasoning_content: None,
        tool_calls: vec![maraton_model::ToolCallRequest {
            call_id: "call-unknown".into(),
            tool_id: "observe.status".into(),
            arguments: serde_json::json!({"path": "readme", "extra": "no"}),
        }],
        finish_reason: Some("tool_calls".into()),
        usage: None,
        model: Some("Qwen3.5-9B".into()),
        request_id: Some("req".into()),
    };
    assert!(core
        .parse_model_tool_calls(
            &unknown,
            std::collections::HashSet::from(["observe".into()])
        )
        .is_err());
}

#[tokio::test]
async fn core_ask_model_uses_context_without_execution() {
    let root = std::env::temp_dir().join("maraton-core-ask");
    let mut core = MaratonCore::open_disconnected(&root).unwrap();
    core.context_mut().set_system("hedef");
    core.context_mut().push_user("selam");
    let err = core
        .ask_model(
            std::collections::HashSet::new(),
            &CancellationToken::default(),
        )
        .await
        .unwrap_err();
    assert_eq!(err, ModelError::NotConnected);
    assert!(core.execution_enabled());
}
