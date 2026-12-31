use async_trait::async_trait;
use maraton_core::{AgentLimits, MaratonCore, TaskStatus};
use maraton_model::{
    CancellationToken, ChatRequest, ChatResponse, ModelClient, ModelError, ProviderStatus,
    StreamEvent, ToolCallRequest,
};
use serde_json::json;
use std::collections::{HashSet, VecDeque};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

struct ScriptedModel {
    responses: Mutex<VecDeque<Result<ChatResponse, ModelError>>>,
    delay_ms: u64,
    ready_error: Option<ModelError>,
    calls: Arc<AtomicUsize>,
    tool_calling: bool,
}

impl ScriptedModel {
    fn new(responses: Vec<Result<ChatResponse, ModelError>>) -> Self {
        Self {
            responses: Mutex::new(responses.into()),
            delay_ms: 0,
            ready_error: None,
            calls: Arc::new(AtomicUsize::new(0)),
            tool_calling: true,
        }
    }

    fn counter(&self) -> Arc<AtomicUsize> {
        Arc::clone(&self.calls)
    }

    fn with_delay(mut self, delay_ms: u64) -> Self {
        self.delay_ms = delay_ms;
        self
    }

    fn with_ready_error(mut self, error: ModelError) -> Self {
        self.ready_error = Some(error);
        self
    }
}

#[async_trait]
impl ModelClient for ScriptedModel {
    async fn chat(
        &self,
        _request: &ChatRequest,
        cancellation: &CancellationToken,
    ) -> Result<ChatResponse, ModelError> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        if self.delay_ms > 0 {
            tokio::select! {
                _ = cancellation.cancelled() => return Err(ModelError::Cancelled),
                _ = tokio::time::sleep(Duration::from_millis(self.delay_ms)) => {}
            }
        }
        if cancellation.is_cancelled() {
            return Err(ModelError::Cancelled);
        }
        self.responses
            .lock()
            .unwrap()
            .pop_front()
            .unwrap_or(Err(ModelError::InvalidResponse(
                "senaryo yanıtı kalmadı".into(),
            )))
    }

    async fn chat_stream(
        &self,
        request: &ChatRequest,
        cancellation: &CancellationToken,
        _on_event: &mut (dyn FnMut(StreamEvent) + Send),
    ) -> Result<ChatResponse, ModelError> {
        self.chat(request, cancellation).await
    }

    async fn health_check(&self, cancellation: &CancellationToken) -> Result<(), ModelError> {
        self.verify_ready(cancellation).await
    }

    async fn verify_ready(&self, _cancellation: &CancellationToken) -> Result<(), ModelError> {
        if let Some(error) = &self.ready_error {
            return Err(error.clone());
        }
        Ok(())
    }

    fn provider_status(&self) -> ProviderStatus {
        ProviderStatus {
            kind: "scripted".into(),
            name: "scripted".into(),
            base_url: String::new(),
            model: "Qwen3.5-9B".into(),
            streaming: false,
            tool_calling: self.tool_calling,
        }
    }
}

fn text_response(content: &str) -> ChatResponse {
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

fn tool_response(tool_id: &str, arguments: serde_json::Value) -> ChatResponse {
    ChatResponse {
        content: None,
        reasoning_content: None,
        tool_calls: vec![ToolCallRequest {
            call_id: "call-1".into(),
            tool_id: tool_id.into(),
            arguments,
        }],
        finish_reason: Some("tool_calls".into()),
        usage: None,
        model: Some("Qwen3.5-9B".into()),
        request_id: Some("req".into()),
    }
}

fn temp_root(name: &str) -> std::path::PathBuf {
    std::env::temp_dir().join(format!(
        "maraton-agent-{name}-{}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ))
}

fn open_scripted(name: &str, model: ScriptedModel) -> MaratonCore {
    MaratonCore::open_with_model(&temp_root(name), Box::new(model), 16384).unwrap()
}

fn register_observe(core: &mut MaratonCore) {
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
    core.register_tool_handler(
        "observe.status",
        std::sync::Arc::new(maraton_tools::test_handlers::EchoOkHandler),
    )
    .unwrap();
}

fn perms() -> HashSet<String> {
    HashSet::from(["observe".into()])
}

#[tokio::test]
async fn simple_final_answer_completes_task() {
    let mut core = open_scripted(
        "final",
        ScriptedModel::new(vec![Ok(text_response("Merhaba, hedef anlaşıldı."))]),
    );
    let task_id = core.create_task("Bana kısa bir selam ver").unwrap();
    let task = core
        .run_task(&task_id, HashSet::new(), &CancellationToken::default())
        .await
        .unwrap();
    assert_eq!(task.status, TaskStatus::Completed);
    assert!(task.completion_claim);
    assert!(!task.verified_success);
    assert_eq!(
        task.final_answer.as_deref(),
        Some("Merhaba, hedef anlaşıldı.")
    );
    assert!(core.execution_enabled());
}

#[tokio::test]
async fn planning_then_final_answer_completes() {
    let mut core = open_scripted(
        "plan",
        ScriptedModel::new(vec![
            Ok(text_response(
                r#"{"decision":"continue_planning","plan":{"steps":[{"id":"1","description":"hedefi netleştir"}]}}"#,
            )),
            Ok(text_response(
                r#"{"decision":"final_answer","answer":"Plan uygulandı ve cevap hazır."}"#,
            )),
        ]),
    );
    let task_id = core.create_task("İki adımlı bir özet hazırla").unwrap();
    let task = core
        .run_task(&task_id, HashSet::new(), &CancellationToken::default())
        .await
        .unwrap();
    assert_eq!(task.status, TaskStatus::Completed);
    assert_eq!(task.model_turns, 2);
    assert!(!task.plan_history.is_empty());
    assert!(!task.verified_success);
}

#[tokio::test]
async fn valid_tool_call_executes_and_continues_loop() {
    let mut core = open_scripted(
        "tool",
        ScriptedModel::new(vec![
            Ok(tool_response("observe.status", json!({"path":"readme"}))),
            Ok(text_response(
                r#"{"decision":"final_answer","answer":"Gözlem sonucu alındı."}"#,
            )),
        ]),
    );
    register_observe(&mut core);
    let task_id = core.create_task("readme durumunu gözle").unwrap();
    let task = core
        .run_task(&task_id, perms(), &CancellationToken::default())
        .await
        .unwrap();
    assert_eq!(task.status, TaskStatus::Completed);
    assert_eq!(task.tool_candidates.len(), 1);
    assert_eq!(task.execution_results.len(), 1);
    assert!(task.execution_results[0].execution_performed);
    assert!(task.completion_claim);
    assert!(!task.verified_success);
    assert!(task
        .context_messages
        .iter()
        .any(|item| item.contains("succeeded") || item.contains("executed")));
    assert!(core
        .gateway
        .execute("observe.status", &json!({"path":"readme"}))
        .is_err());
}

#[tokio::test]
async fn unknown_tool_is_rejected() {
    let mut core = open_scripted(
        "unknown-tool",
        ScriptedModel::new(vec![Ok(tool_response("missing.tool", json!({"path":"x"})))]),
    );
    register_observe(&mut core);
    let task_id = core.create_task("bilinmeyen araç").unwrap();
    let task = core
        .run_task(&task_id, perms(), &CancellationToken::default())
        .await
        .unwrap();
    assert_eq!(task.status, TaskStatus::Failed);
    assert!(task.error.is_some());
    assert!(!task.verified_success);
}

#[tokio::test]
async fn invalid_tool_arguments_are_rejected() {
    let mut core = open_scripted(
        "bad-args",
        ScriptedModel::new(vec![Ok(tool_response(
            "observe.status",
            json!({"path":"readme","extra":"no"}),
        ))]),
    );
    register_observe(&mut core);
    let task_id = core.create_task("geçersiz argüman").unwrap();
    let task = core
        .run_task(&task_id, perms(), &CancellationToken::default())
        .await
        .unwrap();
    assert_eq!(task.status, TaskStatus::Failed);
    assert!(task
        .gateway_results
        .iter()
        .all(|item| !item.execution_performed));
}

#[tokio::test]
async fn model_risk_override_has_no_effect() {
    let mut core = open_scripted(
        "risk",
        ScriptedModel::new(vec![Ok(tool_response(
            "observe.status",
            json!({"path":"readme","risk_level":"observation","permissions":["admin"]}),
        ))]),
    );
    register_observe(&mut core);
    let task_id = core.create_task("risk manipülasyonu").unwrap();
    let task = core
        .run_task(&task_id, perms(), &CancellationToken::default())
        .await
        .unwrap();
    assert_eq!(task.status, TaskStatus::Failed);
    assert!(task
        .gateway_results
        .iter()
        .all(|item| !item.execution_performed));
    assert!(core.execution_enabled());
}

#[tokio::test]
async fn broken_model_response_is_invalid() {
    let mut core = open_scripted(
        "broken",
        ScriptedModel::new(vec![Ok(ChatResponse {
            content: None,
            reasoning_content: None,
            tool_calls: Vec::new(),
            finish_reason: Some("stop".into()),
            usage: None,
            model: Some("Qwen3.5-9B".into()),
            request_id: Some("req".into()),
        })]),
    );
    let task_id = core.create_task("bozuk yanıt").unwrap();
    let task = core
        .run_task(&task_id, HashSet::new(), &CancellationToken::default())
        .await
        .unwrap();
    assert_eq!(task.status, TaskStatus::Failed);
    assert_eq!(task.last_decision.as_deref(), Some("InvalidDecision"));
}

#[tokio::test]
async fn model_connection_error_fails_task() {
    let mut core = open_scripted(
        "conn",
        ScriptedModel::new(Vec::new()).with_ready_error(ModelError::NotConnected),
    );
    let task_id = core.create_task("bağlantı yok").unwrap();
    let task = core
        .run_task(&task_id, HashSet::new(), &CancellationToken::default())
        .await
        .unwrap();
    assert_eq!(task.status, TaskStatus::Failed);
    assert_eq!(task.last_decision.as_deref(), Some("ModelError"));
}

#[tokio::test]
async fn cancellation_stops_task_before_new_model_call() {
    let model = ScriptedModel::new(vec![Ok(text_response("geç"))]).with_delay(400);
    let calls = Arc::new(AtomicUsize::new(0));
    let _ = calls;
    let mut core = open_scripted("cancel", model);
    let task_id = core.create_task("iptal").unwrap();
    let token = CancellationToken::default();
    let token_clone = token.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(40)).await;
        token_clone.cancel();
    });
    let task = core
        .run_task(&task_id, HashSet::new(), &token)
        .await
        .unwrap();
    assert_eq!(task.status, TaskStatus::Cancelled);
    assert!(task.cancelled);
}

#[tokio::test]
async fn max_turns_stops_loop() {
    let mut core = open_scripted(
        "turns",
        ScriptedModel::new(vec![
            Ok(text_response(
                r#"{"decision":"continue_planning","plan":{"steps":[{"id":"1","description":"a"}]}}"#,
            )),
            Ok(text_response(
                r#"{"decision":"continue_planning","plan":{"steps":[{"id":"2","description":"b"}]}}"#,
            )),
            Ok(text_response(
                r#"{"decision":"continue_planning","plan":{"steps":[{"id":"3","description":"c"}]}}"#,
            )),
        ]),
    );
    core.set_agent_limits(AgentLimits {
        max_turns: 2,
        ..AgentLimits::default()
    })
    .unwrap();
    let task_id = core.create_task("uzun plan").unwrap();
    let task = core
        .run_task(&task_id, HashSet::new(), &CancellationToken::default())
        .await
        .unwrap();
    assert_eq!(task.status, TaskStatus::Failed);
    assert!(task.error.as_deref().unwrap_or("").contains("tur"));
    assert_eq!(task.model_turns, 2);
}

#[tokio::test]
async fn task_timeout_stops_loop() {
    let mut core = open_scripted(
        "timeout",
        ScriptedModel::new(vec![Ok(text_response("geç"))]).with_delay(250),
    );
    core.set_agent_limits(AgentLimits {
        task_timeout_ms: 40,
        model_timeout_ms: 5_000,
        ..AgentLimits::default()
    })
    .unwrap();
    let task_id = core.create_task("zaman aşımı").unwrap();
    let task = core
        .run_task(&task_id, HashSet::new(), &CancellationToken::default())
        .await
        .unwrap();
    assert_eq!(task.status, TaskStatus::Failed);
    assert!(task.error.as_deref().unwrap_or("").contains("görev zaman"));
}

#[tokio::test]
async fn model_request_timeout_fails_task() {
    let mut core = open_scripted(
        "model-timeout",
        ScriptedModel::new(vec![Ok(text_response("geç"))]).with_delay(250),
    );
    core.set_agent_limits(AgentLimits {
        task_timeout_ms: 5_000,
        model_timeout_ms: 40,
        ..AgentLimits::default()
    })
    .unwrap();
    let task_id = core.create_task("model zaman aşımı").unwrap();
    let task = core
        .run_task(&task_id, HashSet::new(), &CancellationToken::default())
        .await
        .unwrap();
    assert_eq!(task.status, TaskStatus::Failed);
    assert!(task.error.as_deref().unwrap_or("").contains("model"));
    assert!(task.error.as_deref().unwrap_or("").contains("zaman"));
    assert!(!task.verified_success);
}

#[tokio::test]
async fn context_budget_overflow_fails_task() {
    let mut core = MaratonCore::open_with_model(
        &temp_root("budget"),
        Box::new(ScriptedModel::new(vec![Ok(text_response("cevap"))])),
        4,
    )
    .unwrap();
    let task_id = core
        .create_task("bu hedef bağlam bütçesini aşacak kadar uzun bir kullanıcı hedefidir ve birçok kelime içerir")
        .unwrap();
    let task = core
        .run_task(&task_id, HashSet::new(), &CancellationToken::default())
        .await
        .unwrap();
    assert_eq!(task.status, TaskStatus::Failed);
    assert!(
        task.error.as_deref().unwrap_or("").contains("bağlam")
            || task.error.as_deref().unwrap_or("").contains("bütçe")
    );
}

#[tokio::test]
async fn repeated_same_decision_is_stopped() {
    let repeated =
        r#"{"decision":"continue_planning","plan":{"steps":[{"id":"1","description":"aynı"}]}}"#;
    let mut core = open_scripted(
        "repeat",
        ScriptedModel::new(vec![
            Ok(text_response(repeated)),
            Ok(text_response(repeated)),
            Ok(text_response(repeated)),
        ]),
    );
    core.set_agent_limits(AgentLimits {
        max_repeated_decisions: 2,
        ..AgentLimits::default()
    })
    .unwrap();
    let task_id = core.create_task("tekrar").unwrap();
    let task = core
        .run_task(&task_id, HashSet::new(), &CancellationToken::default())
        .await
        .unwrap();
    assert_eq!(task.status, TaskStatus::Failed);
    assert!(task.error.as_deref().unwrap_or("").contains("tekrar"));
}

#[tokio::test]
async fn task_contexts_do_not_leak() {
    let mut core = open_scripted(
        "leak",
        ScriptedModel::new(vec![
            Ok(text_response("birinci cevap")),
            Ok(text_response("ikinci cevap")),
        ]),
    );
    let first = core.create_task("birinci hedef").unwrap();
    let second = core.create_task("ikinci hedef").unwrap();
    core.run_task(&first, HashSet::new(), &CancellationToken::default())
        .await
        .unwrap();
    let second_task = core
        .run_task(&second, HashSet::new(), &CancellationToken::default())
        .await
        .unwrap();
    assert_eq!(second_task.goal, "ikinci hedef");
    assert!(!second_task
        .context_messages
        .iter()
        .any(|item| item.contains("birinci hedef") || item.contains("birinci cevap")));
}

#[test]
fn invalid_task_transitions_are_rejected() {
    let mut task = maraton_core::Task::new("geçiş", AgentLimits::default());
    assert_eq!(task.status, TaskStatus::Created);
    assert!(task.transition(TaskStatus::Completed).is_err());
    task.transition(TaskStatus::Running).unwrap();
    task.transition(TaskStatus::Completed).unwrap();
    assert!(task.transition(TaskStatus::Running).is_err());
}

#[tokio::test]
async fn model_error_during_chat_updates_task() {
    let mut core = open_scripted(
        "chat-err",
        ScriptedModel::new(vec![Err(ModelError::RequestTimeout)]),
    );
    let task_id = core.create_task("model hatası").unwrap();
    let task = core
        .run_task(&task_id, HashSet::new(), &CancellationToken::default())
        .await
        .unwrap();
    assert_eq!(task.status, TaskStatus::Failed);
    assert_eq!(task.last_decision.as_deref(), Some("ModelError"));
    assert!(task.finished_at.is_some());
}

#[tokio::test]
async fn tool_result_never_sets_verified_success() {
    let mut core = open_scripted(
        "exec",
        ScriptedModel::new(vec![
            Ok(tool_response("observe.status", json!({"path":"readme"}))),
            Ok(text_response("gözlem tamam")),
        ]),
    );
    register_observe(&mut core);
    let task_id = core.create_task("yürütme doğrulama değildir").unwrap();
    let task = core
        .run_task(&task_id, perms(), &CancellationToken::default())
        .await
        .unwrap();
    assert!(task
        .execution_results
        .iter()
        .any(|item| item.execution_performed));
    assert!(!task.verified_success);
    assert!(core.execution_enabled());
}

#[tokio::test]
async fn needs_user_input_is_classified() {
    let mut core = open_scripted(
        "ask-user",
        ScriptedModel::new(vec![Ok(text_response(
            r#"{"decision":"needs_user_input","question":"Hangi dosya?"}"#,
        ))]),
    );
    let task_id = core.create_task("dosya seç").unwrap();
    let task = core
        .run_task(&task_id, HashSet::new(), &CancellationToken::default())
        .await
        .unwrap();
    assert_eq!(task.status, TaskStatus::NeedsUserInput);
    assert_eq!(task.last_decision.as_deref(), Some("NeedsUserInput"));
    assert!(!task.verified_success);
}

#[tokio::test]
async fn free_text_missing_info_question_needs_user_input() {
    let mut core = open_scripted(
        "ask-user-text",
        ScriptedModel::new(vec![Ok(text_response(
            "Hangi dosyayı okumak istediğinizi bilmiyorum. Lütfen dosya yolunu belirtiniz.",
        ))]),
    );
    let task_id = core.create_task("dosya seç").unwrap();
    let task = core
        .run_task(&task_id, HashSet::new(), &CancellationToken::default())
        .await
        .unwrap();
    assert_eq!(task.status, TaskStatus::NeedsUserInput);
    assert_eq!(task.last_decision.as_deref(), Some("NeedsUserInput"));
    assert!(task
        .user_question
        .as_deref()
        .unwrap_or("")
        .contains("Hangi"));
    assert!(!task.verified_success);
}

#[tokio::test]
async fn json_final_answer_without_tool_call_completes() {
    let mut core = open_scripted(
        "json-final",
        ScriptedModel::new(vec![Ok(text_response(
            r#"{"decision":"final_answer","answer":"Hedef doğrudan yanıtlandı."}"#,
        ))]),
    );
    let task_id = core.create_task("kısa soru").unwrap();
    let created = core.task_status(&task_id).unwrap();
    assert_eq!(created.status, TaskStatus::Created);
    let task = core
        .run_task(&task_id, HashSet::new(), &CancellationToken::default())
        .await
        .unwrap();
    assert_eq!(task.status, TaskStatus::Completed);
    assert_eq!(
        task.final_answer.as_deref(),
        Some("Hedef doğrudan yanıtlandı.")
    );
    assert!(!task.verified_success);
    assert!(task
        .gateway_results
        .iter()
        .all(|item| !item.execution_performed));
}

#[test]
fn cancel_task_marks_created_task_cancelled() {
    let mut core = open_scripted("cancel-api", ScriptedModel::new(Vec::new()));
    let task_id = core.create_task("iptal edilecek").unwrap();
    core.cancel_task(&task_id).unwrap();
    let task = core.task_status(&task_id).unwrap();
    assert_eq!(task.status, TaskStatus::Cancelled);
    assert!(task.cancelled);
    assert!(!task.verified_success);
}

#[test]
fn agent_system_prompt_is_central_and_complete() {
    let prompt = maraton_core::agent_system_prompt();
    assert!(prompt.contains("uydurma"));
    assert!(prompt.contains("araç"));
    assert!(prompt.contains("tamamlandı"));
    assert_eq!(prompt, maraton_core::agent_system_prompt());
}

fn assert_invalid_limits_are_rejected(name: &str, invalid: AgentLimits, expected_field: &str) {
    let mut core = open_scripted(name, ScriptedModel::new(Vec::new()));
    let previous = AgentLimits {
        max_turns: 5,
        task_timeout_ms: 9_000,
        model_timeout_ms: 8_000,
        max_repeated_decisions: 3,
    };
    core.set_agent_limits(previous).unwrap();
    assert_eq!(core.agent_limits(), previous);

    let err = core.set_agent_limits(invalid).unwrap_err();
    let message = err.to_string();
    assert!(
        message.contains(expected_field),
        "hata mesajı alanı belirtmeli: {message}"
    );
    assert_eq!(core.agent_limits(), previous);
}

#[test]
fn set_agent_limits_rejects_zero_max_turns() {
    assert_invalid_limits_are_rejected(
        "limits-max-turns",
        AgentLimits {
            max_turns: 0,
            ..AgentLimits::default()
        },
        "max_turns",
    );
}

#[test]
fn set_agent_limits_rejects_zero_task_timeout() {
    assert_invalid_limits_are_rejected(
        "limits-task-timeout",
        AgentLimits {
            task_timeout_ms: 0,
            ..AgentLimits::default()
        },
        "task_timeout_ms",
    );
}

#[test]
fn set_agent_limits_rejects_zero_model_timeout() {
    assert_invalid_limits_are_rejected(
        "limits-model-timeout",
        AgentLimits {
            model_timeout_ms: 0,
            ..AgentLimits::default()
        },
        "model_timeout_ms",
    );
}

#[test]
fn set_agent_limits_rejects_zero_repeated_decisions() {
    assert_invalid_limits_are_rejected(
        "limits-repeated",
        AgentLimits {
            max_repeated_decisions: 0,
            ..AgentLimits::default()
        },
        "max_repeated_decisions",
    );
}

#[test]
fn set_agent_limits_keeps_previous_valid_configuration() {
    let mut core = open_scripted("limits-keep", ScriptedModel::new(Vec::new()));
    let previous = AgentLimits {
        max_turns: 4,
        task_timeout_ms: 7_000,
        model_timeout_ms: 6_000,
        max_repeated_decisions: 4,
    };
    core.set_agent_limits(previous).unwrap();
    let err = core
        .set_agent_limits(AgentLimits {
            max_turns: 0,
            task_timeout_ms: 0,
            model_timeout_ms: 0,
            max_repeated_decisions: 0,
        })
        .unwrap_err();
    assert!(!err.to_string().is_empty());
    assert_eq!(core.agent_limits(), previous);
}

#[test]
fn set_agent_limits_applies_valid_configuration() {
    let mut core = open_scripted("limits-apply", ScriptedModel::new(Vec::new()));
    let next = AgentLimits {
        max_turns: 3,
        task_timeout_ms: 4_000,
        model_timeout_ms: 3_000,
        max_repeated_decisions: 5,
    };
    core.set_agent_limits(next).unwrap();
    assert_eq!(core.agent_limits(), next);
}

struct CancelAfterReplyModel {
    token: CancellationToken,
    response: ChatResponse,
    calls: Arc<AtomicUsize>,
}

#[async_trait]
impl ModelClient for CancelAfterReplyModel {
    async fn chat(
        &self,
        _request: &ChatRequest,
        cancellation: &CancellationToken,
    ) -> Result<ChatResponse, ModelError> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        if cancellation.is_cancelled() || self.token.is_cancelled() {
            return Err(ModelError::Cancelled);
        }
        self.token.cancel();
        Ok(self.response.clone())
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

struct StartedSleepHandler {
    started: Arc<AtomicUsize>,
    delay_ms: u64,
}

#[async_trait]
impl maraton_tools::ToolHandler for StartedSleepHandler {
    fn cancellation_support(&self) -> maraton_tools::CancellationSupport {
        maraton_tools::CancellationSupport::Cooperative
    }

    async fn run(
        &self,
        ctx: maraton_tools::HandlerContext,
    ) -> Result<serde_json::Value, maraton_tools::HandlerError> {
        self.started.fetch_add(1, Ordering::SeqCst);
        tokio::select! {
            _ = ctx.cancel.cancelled() => Err(maraton_tools::HandlerError::Cancelled),
            _ = tokio::time::sleep(Duration::from_millis(self.delay_ms)) => Ok(json!({"ok": true})),
        }
    }
}

#[tokio::test]
async fn cancellation_token_cancel_is_visible() {
    let token = CancellationToken::new();
    assert!(!token.is_cancelled());
    token.cancel();
    assert!(token.is_cancelled());
    token.cancelled().await;
}

#[tokio::test]
async fn cancel_before_model_call_does_not_invoke_model() {
    let model = ScriptedModel::new(vec![Ok(text_response("geç"))]);
    let calls = model.counter();
    let mut core = open_scripted("cancel-before-model", model);
    let task_id = core.create_task("iptal").unwrap();
    let token = CancellationToken::new();
    token.cancel();
    let task = core
        .run_task(&task_id, HashSet::new(), &token)
        .await
        .unwrap();
    assert_eq!(task.status, TaskStatus::Cancelled);
    assert_eq!(calls.load(Ordering::SeqCst), 0);
    assert_eq!(task.model_calls, 0);
}

#[tokio::test]
async fn cancel_during_model_call_does_not_start_next_turn() {
    let model = ScriptedModel::new(vec![
        Ok(text_response(
            r#"{"decision":"continue_planning","plan":{"steps":[{"id":"1","description":"a"}]}}"#,
        )),
        Ok(text_response("ikinci tur olmamalı")),
    ])
    .with_delay(400);
    let calls = model.counter();
    let mut core = open_scripted("cancel-during-model", model);
    let task_id = core.create_task("iptal").unwrap();
    let token = CancellationToken::new();
    let token_clone = token.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(40)).await;
        token_clone.cancel();
    });
    let task = core
        .run_task(&task_id, HashSet::new(), &token)
        .await
        .unwrap();
    assert_eq!(task.status, TaskStatus::Cancelled);
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    assert!(task.model_turns <= 1);
}

#[tokio::test]
async fn cancel_after_model_response_does_not_start_tool() {
    let calls = Arc::new(AtomicUsize::new(0));
    let started = Arc::new(AtomicUsize::new(0));
    let token = CancellationToken::new();
    let mut core = MaratonCore::open_with_model(
        &temp_root("cancel-after-model"),
        Box::new(CancelAfterReplyModel {
            token: token.clone(),
            response: tool_response("observe.status", json!({"path": "readme"})),
            calls: Arc::clone(&calls),
        }),
        16384,
    )
    .unwrap();
    register_observe(&mut core);
    core.register_tool_handler(
        "observe.status",
        Arc::new(StartedSleepHandler {
            started: Arc::clone(&started),
            delay_ms: 200,
        }),
    )
    .unwrap();
    let task_id = core.create_task("iptal").unwrap();
    let task = core.run_task(&task_id, perms(), &token).await.unwrap();
    assert_eq!(task.status, TaskStatus::Cancelled);
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    assert_eq!(started.load(Ordering::SeqCst), 0);
    assert!(task.execution_results.is_empty());
}

#[tokio::test]
async fn cancel_before_tool_call_does_not_invoke_handler() {
    let model = ScriptedModel::new(vec![Ok(tool_response(
        "observe.status",
        json!({"path": "readme"}),
    ))]);
    let calls = model.counter();
    let started = Arc::new(AtomicUsize::new(0));
    let mut core = open_scripted("cancel-before-tool", model);
    register_observe(&mut core);
    core.register_tool_handler(
        "observe.status",
        Arc::new(StartedSleepHandler {
            started: Arc::clone(&started),
            delay_ms: 200,
        }),
    )
    .unwrap();
    let task_id = core.create_task("iptal").unwrap();
    core.cancel_task(&task_id).unwrap();
    let task = core
        .run_task(&task_id, perms(), &CancellationToken::default())
        .await
        .unwrap();
    assert_eq!(task.status, TaskStatus::Cancelled);
    assert_eq!(calls.load(Ordering::SeqCst), 0);
    assert_eq!(started.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn cancel_during_tool_execution_stops_cancellable_handler() {
    let model = ScriptedModel::new(vec![
        Ok(tool_response("observe.status", json!({"path": "readme"}))),
        Ok(text_response("ikinci tur olmamalı")),
    ]);
    let calls = model.counter();
    let started = Arc::new(AtomicUsize::new(0));
    let mut core = open_scripted("cancel-during-tool", model);
    register_observe(&mut core);
    core.register_tool_handler(
        "observe.status",
        Arc::new(StartedSleepHandler {
            started: Arc::clone(&started),
            delay_ms: 500,
        }),
    )
    .unwrap();
    let task_id = core.create_task("iptal").unwrap();
    let token = CancellationToken::new();
    let token_clone = token.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(40)).await;
        token_clone.cancel();
    });
    let task = core.run_task(&task_id, perms(), &token).await.unwrap();
    assert_eq!(task.status, TaskStatus::Cancelled);
    assert_eq!(started.load(Ordering::SeqCst), 1);
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    assert_eq!(
        task.execution_results[0].status,
        maraton_tools::ExecutionStatus::Cancelled
    );
}

#[tokio::test]
async fn uncancellable_handler_is_not_reported_cancelled_by_loop() {
    let model = ScriptedModel::new(vec![
        Ok(tool_response("observe.status", json!({"path": "readme"}))),
        Ok(text_response("ikinci tur olmamalı")),
    ]);
    let calls = model.counter();
    let mut core = open_scripted("uncancel-loop", model);
    register_observe(&mut core);
    core.register_tool_handler(
        "observe.status",
        Arc::new(maraton_tools::test_handlers::UncancellableSleepHandler { delay_ms: 80 }),
    )
    .unwrap();
    let task_id = core.create_task("iptal").unwrap();
    let token = CancellationToken::new();
    let token_clone = token.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(20)).await;
        token_clone.cancel();
    });
    let task = core.run_task(&task_id, perms(), &token).await.unwrap();
    assert_eq!(task.status, TaskStatus::Cancelled);
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    assert_eq!(
        task.execution_results[0].status,
        maraton_tools::ExecutionStatus::Succeeded
    );
    assert_ne!(
        task.execution_results[0].status,
        maraton_tools::ExecutionStatus::Cancelled
    );
}

#[tokio::test]
async fn cancel_does_not_start_another_loop_turn() {
    let model = ScriptedModel::new(vec![
        Ok(text_response(
            r#"{"decision":"continue_planning","plan":{"steps":[{"id":"1","description":"a"}]}}"#,
        )),
        Ok(text_response("ikinci tur olmamalı")),
    ]);
    let calls = model.counter();
    let token = CancellationToken::new();
    let mut core = MaratonCore::open_with_model(
        &temp_root("cancel-no-next-turn"),
        Box::new(CancelAfterReplyModel {
            token: token.clone(),
            response: text_response(
                r#"{"decision":"continue_planning","plan":{"steps":[{"id":"1","description":"a"}]}}"#,
            ),
            calls: Arc::clone(&calls),
        }),
        16384,
    )
    .unwrap();
    let _ = model;
    let task_id = core.create_task("iptal").unwrap();
    let task = core
        .run_task(&task_id, HashSet::new(), &token)
        .await
        .unwrap();
    assert_eq!(task.status, TaskStatus::Cancelled);
    assert_eq!(calls.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn timeout_is_failed_not_cancelled() {
    let mut core = open_scripted(
        "timeout-not-cancel",
        ScriptedModel::new(vec![Ok(text_response("geç"))]).with_delay(250),
    );
    core.set_agent_limits(AgentLimits {
        task_timeout_ms: 40,
        model_timeout_ms: 5_000,
        ..AgentLimits::default()
    })
    .unwrap();
    let task_id = core.create_task("zaman aşımı").unwrap();
    let task = core
        .run_task(&task_id, HashSet::new(), &CancellationToken::default())
        .await
        .unwrap();
    assert_eq!(task.status, TaskStatus::Failed);
    assert_ne!(task.status, TaskStatus::Cancelled);
    assert!(!task.cancelled);
    assert!(task.error.as_deref().unwrap_or("").contains("görev zaman"));
}

#[tokio::test]
async fn user_cancel_is_not_reported_as_timeout() {
    let model = ScriptedModel::new(vec![Ok(text_response("geç"))]).with_delay(400);
    let mut core = open_scripted("cancel-not-timeout", model);
    core.set_agent_limits(AgentLimits {
        task_timeout_ms: 5_000,
        model_timeout_ms: 5_000,
        ..AgentLimits::default()
    })
    .unwrap();
    let task_id = core.create_task("iptal").unwrap();
    let token = CancellationToken::new();
    let token_clone = token.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(40)).await;
        token_clone.cancel();
    });
    let task = core
        .run_task(&task_id, HashSet::new(), &token)
        .await
        .unwrap();
    assert_eq!(task.status, TaskStatus::Cancelled);
    assert!(task.cancelled);
    assert!(!task.error.as_deref().unwrap_or("").contains("zaman aşımı"));
}

#[tokio::test]
async fn task_timeout_during_tool_stops_without_new_model_call() {
    let model = ScriptedModel::new(vec![
        Ok(tool_response("observe.status", json!({"path": "readme"}))),
        Ok(text_response("ikinci tur olmamalı")),
    ]);
    let calls = model.counter();
    let started = Arc::new(AtomicUsize::new(0));
    let mut core = open_scripted("timeout-during-tool", model);
    register_observe(&mut core);
    core.register_tool_handler(
        "observe.status",
        Arc::new(StartedSleepHandler {
            started: Arc::clone(&started),
            delay_ms: 500,
        }),
    )
    .unwrap();
    core.set_agent_limits(AgentLimits {
        task_timeout_ms: 80,
        model_timeout_ms: 5_000,
        ..AgentLimits::default()
    })
    .unwrap();
    let task_id = core.create_task("zaman aşımı").unwrap();
    let started_at = std::time::Instant::now();
    let task = core
        .run_task(&task_id, perms(), &CancellationToken::default())
        .await
        .unwrap();
    assert_eq!(task.status, TaskStatus::Failed);
    assert!(!task.cancelled);
    assert!(task.error.as_deref().unwrap_or("").contains("görev zaman"));
    assert_eq!(started.load(Ordering::SeqCst), 1);
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    assert!(started_at.elapsed() < Duration::from_millis(400));
}

fn truncated_response(content: &str) -> ChatResponse {
    let mut response = text_response(content);
    response.finish_reason = Some("length".into());
    response
}

#[tokio::test]
async fn truncated_output_is_not_completion_claim() {
    let mut core = open_scripted(
        "truncated",
        ScriptedModel::new(vec![
            Ok(truncated_response(
                "Dosyayı oluşturacağım, önce dizini kontrol edeyim",
            )),
            Ok(text_response("Yazma aracı kapalı; dosya oluşturulamadı.")),
        ]),
    );
    let task_id = core.create_task("hello_live.txt oluştur").unwrap();
    let task = core
        .run_task(&task_id, HashSet::new(), &CancellationToken::default())
        .await
        .unwrap();
    assert_eq!(task.status, TaskStatus::Completed);
    assert!(task.completion_claim);
    assert!(!task.verified_success);
    assert_eq!(
        task.final_answer.as_deref(),
        Some("Yazma aracı kapalı; dosya oluşturulamadı.")
    );
}

#[tokio::test]
async fn repeated_truncated_output_fails_closed() {
    let mut core = open_scripted(
        "truncated-twice",
        ScriptedModel::new(vec![
            Ok(truncated_response("kesik bir")),
            Ok(truncated_response("kesik iki")),
        ]),
    );
    let task_id = core.create_task("uzun plan").unwrap();
    let task = core
        .run_task(&task_id, HashSet::new(), &CancellationToken::default())
        .await
        .unwrap();
    assert_eq!(task.status, TaskStatus::Failed);
    assert!(!task.completion_claim);
    assert!(!task.verified_success);
    assert!(task
        .error
        .as_deref()
        .unwrap_or("")
        .contains("kesilmiş model çıktısı"));
}

fn register_browser_click(core: &mut MaratonCore) {
    core.gateway
        .registry_mut_for_tests()
        .register(
            "test.interact",
            "test.interact",
            "etkileşim",
            json!({"type":"object","properties":{"selector":{"type":"string"}},"required":["selector"],"additionalProperties":false}),
            json!({"type":"object","properties":{"ok":{"type":"boolean"}},"required":["ok"],"additionalProperties":false}),
            vec!["observe".into()],
            "browser_interaction",
            5.0,
            "none",
            "non_idempotent",
            true,
        )
        .unwrap();
    core.register_tool_handler(
        "test.interact",
        std::sync::Arc::new(maraton_tools::test_handlers::EchoOkHandler),
    )
    .unwrap();
}

#[tokio::test]
async fn approval_required_tool_pauses_until_user_approves() {
    let model = ScriptedModel::new(vec![
        Ok(tool_response("test.interact", json!({"selector": "#go"}))),
        Ok(text_response("tıklama tamam")),
    ]);
    let mut core = open_scripted("approval-pause", model);
    register_browser_click(&mut core);
    let task_id = core.create_task("tıkla").unwrap();
    let paused = core
        .run_task(&task_id, perms(), &CancellationToken::default())
        .await
        .unwrap();
    assert_eq!(paused.status, TaskStatus::AwaitingApproval);
    assert!(paused.pending_approval_id.is_some());
    assert!(paused
        .execution_results
        .iter()
        .all(|item| !item.handler_invoked));
    assert!(!paused.verified_success);
    let approval_id = paused.pending_approval_id.clone().unwrap();
    assert!(core.approve_task(&task_id, "appr-forged").is_err());
    core.approve_task(&task_id, &approval_id).unwrap();
    let done = core
        .run_task(&task_id, perms(), &CancellationToken::default())
        .await
        .unwrap();
    assert_eq!(done.status, TaskStatus::Completed);
    assert!(done
        .execution_results
        .iter()
        .any(|item| item.handler_invoked && item.tool_id == "test.interact"));
    assert!(!done.verified_success);
}

#[tokio::test]
async fn approval_cannot_be_replayed_or_minted_by_model() {
    let model = ScriptedModel::new(vec![Ok(tool_response(
        "test.interact",
        json!({"selector": "#go"}),
    ))]);
    let mut core = open_scripted("approval-replay", model);
    register_browser_click(&mut core);
    let task_id = core.create_task("tıkla").unwrap();
    let paused = core
        .run_task(&task_id, perms(), &CancellationToken::default())
        .await
        .unwrap();
    let approval_id = paused.pending_approval_id.clone().unwrap();
    core.approve_task(&task_id, &approval_id).unwrap();
    let after = core
        .run_task(&task_id, perms(), &CancellationToken::default())
        .await
        .unwrap();
    assert_ne!(after.status, TaskStatus::AwaitingApproval);
    assert!(core.approve_task(&task_id, &approval_id).is_err());
}
