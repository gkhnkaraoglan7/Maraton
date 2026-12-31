use async_trait::async_trait;
use maraton_core::{MaratonCore, TaskStatus};
use maraton_model::{
    CancellationToken, ChatRequest, ChatResponse, ModelClient, ModelError, ProviderStatus,
    StreamEvent, ToolCallRequest,
};
use maraton_tools::test_handlers::{EchoOkHandler, FailHandler, SleepHandler};
use maraton_tools::ExecutionStatus;
use serde_json::json;
use std::collections::{HashSet, VecDeque};
use std::sync::{Arc, Mutex};
use std::time::Duration;

struct ScriptedModel {
    responses: Mutex<VecDeque<ChatResponse>>,
    seen_tool_messages: Mutex<Vec<String>>,
}

impl ScriptedModel {
    fn new(responses: Vec<ChatResponse>) -> Self {
        Self {
            responses: Mutex::new(responses.into()),
            seen_tool_messages: Mutex::new(Vec::new()),
        }
    }
}

#[async_trait]
impl ModelClient for ScriptedModel {
    async fn chat(
        &self,
        request: &ChatRequest,
        _cancellation: &CancellationToken,
    ) -> Result<ChatResponse, ModelError> {
        for message in &request.messages {
            if message.role == "tool" {
                self.seen_tool_messages
                    .lock()
                    .unwrap()
                    .push(message.content.clone());
            }
        }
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

fn text(content: &str) -> ChatResponse {
    ChatResponse {
        content: Some(content.into()),
        reasoning_content: None,
        tool_calls: Vec::new(),
        finish_reason: Some("stop".into()),
        usage: None,
        model: Some("Qwen3.5-9B".into()),
        request_id: Some("req".into()),
    }
}

fn tool() -> ChatResponse {
    ChatResponse {
        content: None,
        reasoning_content: None,
        tool_calls: vec![ToolCallRequest {
            call_id: "call-1".into(),
            tool_id: "observe.status".into(),
            arguments: json!({"path": "readme"}),
        }],
        finish_reason: Some("tool_calls".into()),
        usage: None,
        model: Some("Qwen3.5-9B".into()),
        request_id: Some("req".into()),
    }
}

fn temp_root(name: &str) -> std::path::PathBuf {
    std::env::temp_dir().join(format!(
        "maraton-core-exec-{name}-{}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ))
}

fn register(core: &mut MaratonCore, handler: Arc<dyn maraton_tools::ToolHandler>) {
    core.gateway
        .registry_mut_for_tests()
        .register(
            "observe.status",
            "observe.status",
            "status",
            json!({"type":"object","properties":{"path":{"type":"string"}},"required":["path"],"additionalProperties":false}),
            json!({"type":"object","properties":{"ok":{"type":"boolean"}},"required":["ok"],"additionalProperties":false}),
            vec!["observe".into()],
            "observation",
            5.0,
            "none",
            "idempotent",
            true,
        )
        .unwrap();
    core.register_tool_handler("observe.status", handler)
        .unwrap();
}

fn perms() -> HashSet<String> {
    HashSet::from(["observe".into()])
}

#[tokio::test]
async fn core_feeds_tool_result_back_to_model_and_continues() {
    let model = ScriptedModel::new(vec![
        tool(),
        text(r#"{"decision":"final_answer","answer":"araç sonucu görüldü"}"#),
    ]);
    let seen = std::ptr::addr_of!(model.seen_tool_messages);
    let _ = seen;
    let mut core =
        MaratonCore::open_with_model(&temp_root("feed"), Box::new(model), 16384).unwrap();
    register(&mut core, Arc::new(EchoOkHandler));
    let task_id = core.create_task("gözle").unwrap();
    let task = core
        .run_task(&task_id, perms(), &CancellationToken::default())
        .await
        .unwrap();
    assert_eq!(task.status, TaskStatus::Completed);
    assert!(task
        .context_messages
        .iter()
        .any(|item| item.contains("succeeded")));
    assert_eq!(task.execution_results[0].status, ExecutionStatus::Succeeded);
    assert!(!task.verified_success);
}

#[tokio::test]
async fn handler_error_is_returned_to_core_without_crashing_loop() {
    let mut core = MaratonCore::open_with_model(
        &temp_root("handler"),
        Box::new(ScriptedModel::new(vec![
            tool(),
            text(r#"{"decision":"final_answer","answer":"hata sonrası karar"}"#),
        ])),
        16384,
    )
    .unwrap();
    register(&mut core, Arc::new(FailHandler));
    let task_id = core.create_task("hata").unwrap();
    let task = core
        .run_task(&task_id, perms(), &CancellationToken::default())
        .await
        .unwrap();
    assert_eq!(task.status, TaskStatus::Completed);
    assert_eq!(task.execution_results[0].status, ExecutionStatus::Failed);
    assert!(!task.execution_results[0].execution_performed);
    assert!(!task.verified_success);
}

#[tokio::test]
async fn tool_success_alone_does_not_set_verified_success() {
    let mut core = MaratonCore::open_with_model(
        &temp_root("verify"),
        Box::new(ScriptedModel::new(vec![tool(), text("tamamlandı")])),
        16384,
    )
    .unwrap();
    register(&mut core, Arc::new(EchoOkHandler));
    let task_id = core.create_task("doğrula").unwrap();
    let task = core
        .run_task(&task_id, perms(), &CancellationToken::default())
        .await
        .unwrap();
    assert!(task.completion_claim);
    assert!(task.execution_results[0].execution_performed);
    assert!(!task.verified_success);
}

#[tokio::test]
async fn cancelled_task_cannot_start_new_tool_execution() {
    let mut core = MaratonCore::open_with_model(
        &temp_root("cancel-exec"),
        Box::new(ScriptedModel::new(vec![tool(), text("geç")])),
        16384,
    )
    .unwrap();
    register(&mut core, Arc::new(SleepHandler { delay_ms: 300 }));
    let task_id = core.create_task("iptal").unwrap();
    core.cancel_task(&task_id).unwrap();
    let task = core
        .run_task(&task_id, perms(), &CancellationToken::default())
        .await
        .unwrap();
    assert_eq!(task.status, TaskStatus::Cancelled);
    assert!(task.execution_results.is_empty());
    assert!(!task.verified_success);
}

#[tokio::test]
async fn task_remains_visible_for_status_and_cancel_apis() {
    let mut core = MaratonCore::open_with_model(
        &temp_root("visible"),
        Box::new(ScriptedModel::new(vec![
            tool(),
            text(r#"{"decision":"final_answer","answer":"görünür kaldı"}"#),
        ])),
        16384,
    )
    .unwrap();
    register(&mut core, Arc::new(EchoOkHandler));
    let task_id = core.create_task("görünür").unwrap();
    assert_eq!(
        core.task_status(&task_id).unwrap().status,
        TaskStatus::Created
    );
    let task = core
        .run_task(&task_id, perms(), &CancellationToken::default())
        .await
        .unwrap();
    assert_eq!(task.status, TaskStatus::Completed);
    assert_eq!(
        core.task_status(&task_id).unwrap().status,
        TaskStatus::Completed
    );
    assert!(!task.execution_results.is_empty());
    assert_eq!(core.task_status(&task_id).unwrap().id, task_id);

    let mut cancel_core = MaratonCore::open_with_model(
        &temp_root("visible-cancel"),
        Box::new(ScriptedModel::new(vec![text("hazır")])),
        16384,
    )
    .unwrap();
    let cancel_id = cancel_core.create_task("iptal görünür").unwrap();
    cancel_core.cancel_task(&cancel_id).unwrap();
    assert_eq!(
        cancel_core.task_status(&cancel_id).unwrap().status,
        TaskStatus::Cancelled
    );
}

#[tokio::test]
async fn execution_timeout_does_not_crash_agent_loop() {
    let mut core = MaratonCore::open_with_model(
        &temp_root("timeout-loop"),
        Box::new(ScriptedModel::new(vec![
            tool(),
            text(r#"{"decision":"final_answer","answer":"zaman aşımı sonrası"}"#),
        ])),
        16384,
    )
    .unwrap();
    core.gateway
        .registry_mut_for_tests()
        .register(
            "observe.status",
            "observe.status",
            "status",
            json!({"type":"object","properties":{"path":{"type":"string"}},"required":["path"],"additionalProperties":false}),
            json!({"type":"object","properties":{"ok":{"type":"boolean"}},"required":["ok"],"additionalProperties":false}),
            vec!["observe".into()],
            "observation",
            0.05,
            "none",
            "idempotent",
            true,
        )
        .unwrap();
    core.register_tool_handler("observe.status", Arc::new(SleepHandler { delay_ms: 300 }))
        .unwrap();
    let task_id = core.create_task("timeout").unwrap();
    let task = core
        .run_task(&task_id, perms(), &CancellationToken::default())
        .await
        .unwrap();
    assert_eq!(task.execution_results[0].status, ExecutionStatus::TimedOut);
    assert_eq!(task.status, TaskStatus::Completed);
    assert!(!task.verified_success);
    let _ = Duration::from_millis(1);
}
