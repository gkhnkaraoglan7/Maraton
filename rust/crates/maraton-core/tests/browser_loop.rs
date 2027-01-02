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
        "maraton-core-browser-{name}-{}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ))
}

#[tokio::test]
async fn agent_loop_returns_browser_tool_result_without_verified_success() {
    let model = ScriptedModel::new(vec![
        ChatResponse {
            content: None,
            reasoning_content: None,
            tool_calls: vec![ToolCallRequest {
                call_id: "call-browser-status".into(),
                tool_id: "browser.status".into(),
                arguments: json!({}),
            }],
            finish_reason: Some("tool_calls".into()),
            usage: None,
            model: Some("Qwen3.5-9B".into()),
            request_id: Some("req".into()),
        },
        ChatResponse {
            content: Some(r#"{"decision":"final_answer","answer":"browser durumu okundu"}"#.into()),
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
        .any(|item| item["function"]["name"] == "browser.status"));
    assert!(catalog
        .iter()
        .any(|item| item["function"]["name"] == "browser.navigate"));
    let navigate = catalog
        .iter()
        .find(|item| item["function"]["name"] == "browser.navigate")
        .unwrap();
    let navigate_description = navigate["function"]["description"].as_str().unwrap_or("");
    assert!(
        navigate_description.contains("her URL için"),
        "browser.navigate her URL için çağrılacağını söylemeli: {navigate_description}"
    );
    let task_id = core.create_task("browser durumunu söyle").unwrap();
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
    assert_eq!(task.execution_results[0].tool_id, "browser.status");
    assert!(task
        .context_messages
        .iter()
        .any(|item| item.contains("browser.status") || item.contains("isolated_profile")));
    assert!(!task.verified_success);
    let engine_result = VerificationEngine::open(&root)
        .unwrap()
        .verify(&VerificationRequest {
            task_id: task_id.clone(),
            expected_result: "ok".into(),
            actual_result: "status".into(),
            evidence_ids: vec![],
            rules: vec![VerificationRule::BrowserSnapshot {
                expected_url: "about:blank".into(),
            }],
        });
    assert_eq!(engine_result.status, VerificationStatus::NotImplemented);
    assert!(!engine_result.verified_success);
}
