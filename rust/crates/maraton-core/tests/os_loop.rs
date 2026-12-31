use async_trait::async_trait;
use maraton_core::{MaratonCore, TaskStatus};
use maraton_model::{
    CancellationToken, ChatRequest, ChatResponse, ModelClient, ModelError, ProviderStatus,
    StreamEvent, ToolCallRequest,
};
use maraton_tools::ExecutionStatus;
use maraton_verification::{
    VerificationEngine, VerificationRequest, VerificationRule, VerificationStatus,
};
use serde_json::json;
use std::collections::{HashSet, VecDeque};
use std::sync::Mutex;

struct ScriptedModel {
    responses: Mutex<VecDeque<ChatResponse>>,
}

impl ScriptedModel {
    fn new(responses: Vec<ChatResponse>) -> Self {
        Self {
            responses: Mutex::new(responses.into()),
        }
    }
}

#[async_trait]
impl ModelClient for ScriptedModel {
    async fn chat(
        &self,
        _request: &ChatRequest,
        _cancellation: &CancellationToken,
    ) -> Result<ChatResponse, ModelError> {
        self.responses
            .lock()
            .unwrap()
            .pop_front()
            .ok_or_else(|| ModelError::InvalidResponse("senaryo yanıtı kalmadı".into()))
    }

    async fn chat_stream(
        &self,
        request: &ChatRequest,
        cancellation: &CancellationToken,
        _on_event: &mut (dyn FnMut(StreamEvent) + Send),
    ) -> Result<ChatResponse, ModelError> {
        self.chat(request, cancellation).await
    }

    async fn health_check(&self, _cancellation: &CancellationToken) -> Result<(), ModelError> {
        Ok(())
    }

    async fn verify_ready(&self, _cancellation: &CancellationToken) -> Result<(), ModelError> {
        Ok(())
    }

    fn provider_status(&self) -> ProviderStatus {
        ProviderStatus {
            kind: "scripted".into(),
            name: "scripted".into(),
            base_url: String::new(),
            model: "Qwen3.5-9B".into(),
            streaming: false,
            tool_calling: true,
        }
    }
}

fn temp_root(name: &str) -> std::path::PathBuf {
    std::env::temp_dir().join(format!(
        "maraton-core-os-{name}-{}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ))
}

#[tokio::test]
async fn agent_loop_runs_structured_terminal_through_core_gateway_policy_executor() {
    let model = ScriptedModel::new(vec![
        ChatResponse {
            content: None,
            reasoning_content: None,
            tool_calls: vec![ToolCallRequest {
                call_id: "call-pwd".into(),
                tool_id: "terminal.run".into(),
                arguments: json!({"executable": "pwd"}),
            }],
            finish_reason: Some("tool_calls".into()),
            usage: None,
            model: Some("Qwen3.5-9B".into()),
            request_id: Some("req".into()),
        },
        ChatResponse {
            content: Some(r#"{"decision":"final_answer","answer":"dizin görüldü"}"#.into()),
            reasoning_content: None,
            tool_calls: Vec::new(),
            finish_reason: Some("stop".into()),
            usage: None,
            model: Some("Qwen3.5-9B".into()),
            request_id: Some("req".into()),
        },
    ]);
    let root = temp_root("loop");
    let mut core = MaratonCore::open_with_model(&root, Box::new(model), 16384).unwrap();
    let catalog = core.model_tool_catalog(HashSet::from(["observe".into()]));
    assert!(catalog
        .iter()
        .any(|item| item["function"]["name"] == "terminal.run"));
    let task_id = core.create_task("çalışma dizinini göster").unwrap();
    let task = core
        .run_task(
            &task_id,
            HashSet::from(["observe".into()]),
            &CancellationToken::default(),
        )
        .await
        .unwrap();
    assert_eq!(task.status, TaskStatus::Completed);
    assert_eq!(task.execution_results.len(), 1);
    assert_eq!(task.execution_results[0].status, ExecutionStatus::Succeeded);
    assert!(task.execution_results[0].execution_performed);
    assert_eq!(task.execution_results[0].tool_id, "terminal.run");
    assert!(task
        .context_messages
        .iter()
        .any(|item| item.contains("stdout") || item.contains("pwd")));
    assert!(!task.verified_success);
    assert!(task.completion_claim);

    let engine_result = VerificationEngine::open(&root)
        .unwrap()
        .verify(&VerificationRequest {
            task_id: task_id.clone(),
            expected_result: "ok".into(),
            actual_result: task.execution_results[0]
                .output
                .as_ref()
                .and_then(|value| value.get("stdout"))
                .and_then(|value| value.as_str())
                .unwrap_or("")
                .into(),
            evidence_ids: vec![],
            rules: vec![VerificationRule::CommandOutput {
                expected_exit_code: 0,
                stdout_contains: Some("/".into()),
            }],
        });
    assert_eq!(engine_result.status, VerificationStatus::Verified);
    assert!(engine_result.verified_success);
    assert!(!task.verified_success);
}

#[tokio::test]
async fn command_output_rule_sets_verified_success_only_after_real_execution() {
    let model = ScriptedModel::new(vec![
        ChatResponse {
            content: None,
            reasoning_content: None,
            tool_calls: vec![ToolCallRequest {
                call_id: "call-pwd".into(),
                tool_id: "terminal.run".into(),
                arguments: json!({"executable": "pwd"}),
            }],
            finish_reason: Some("tool_calls".into()),
            usage: None,
            model: Some("Qwen3.5-9B".into()),
            request_id: Some("req".into()),
        },
        ChatResponse {
            content: Some(
                r#"{"decision":"final_answer","answer":"dizin doğrulandı","verified_success":true}"#
                    .into(),
            ),
            reasoning_content: None,
            tool_calls: Vec::new(),
            finish_reason: Some("stop".into()),
            usage: None,
            model: Some("Qwen3.5-9B".into()),
            request_id: Some("req".into()),
        },
    ]);
    let root = temp_root("cmd-rule");
    let mut core = MaratonCore::open_with_model(&root, Box::new(model), 16384).unwrap();
    let task_id = core.create_task("çalışma dizinini doğrula").unwrap();
    core.set_task_verification_rules(
        &task_id,
        vec![VerificationRule::CommandOutput {
            expected_exit_code: 0,
            stdout_contains: Some("/".into()),
        }],
    )
    .unwrap();
    let task = core
        .run_task(
            &task_id,
            HashSet::from(["observe".into()]),
            &CancellationToken::default(),
        )
        .await
        .unwrap();
    assert_eq!(task.status, TaskStatus::Completed);
    assert!(task.completion_claim);
    assert_eq!(task.verification_status, Some(VerificationStatus::Verified));
    assert!(task.verified_success);
}
