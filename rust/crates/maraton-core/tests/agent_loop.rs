use async_trait::async_trait;
use maraton_core::{AgentLimits, MaratonCore, TaskStatus};
use maraton_model::{
    load_model_config, CancellationToken, ChatRequest, ChatResponse, ModelClient, ModelError,
    OpenAiCompatibleClient, ProviderStatus, StreamEvent, ToolCallRequest,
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
    tool_response_with_id("call-1", tool_id, arguments)
}

fn tool_response_with_id(
    call_id: &str,
    tool_id: &str,
    arguments: serde_json::Value,
) -> ChatResponse {
    ChatResponse {
        content: None,
        reasoning_content: None,
        tool_calls: vec![ToolCallRequest {
            call_id: call_id.into(),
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
        ScriptedModel::new(vec![
            Ok(ChatResponse {
                content: None,
                reasoning_content: None,
                tool_calls: Vec::new(),
                finish_reason: Some("stop".into()),
                usage: None,
                model: Some("Qwen3.5-9B".into()),
                request_id: Some("req".into()),
            }),
            Ok(ChatResponse {
                content: None,
                reasoning_content: None,
                tool_calls: Vec::new(),
                finish_reason: Some("stop".into()),
                usage: None,
                model: Some("Qwen3.5-9B".into()),
                request_id: Some("req-2".into()),
            }),
        ]),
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
    let conversation: Vec<&String> = second_task
        .context_messages
        .iter()
        .filter(|item| !item.starts_with("MARATON bellek verisi"))
        .collect();
    assert!(!conversation
        .iter()
        .any(|item| item.contains("birinci hedef") || item.contains("birinci cevap")));
    assert!(second_task
        .context_messages
        .iter()
        .any(|item| item.contains("ikinci hedef")));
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
async fn factual_answer_mentioning_belirtilmis_is_not_needs_user_input() {
    let mut core = open_scripted(
        "factual-belirt",
        ScriptedModel::new(vec![Ok(text_response(
            "Dosyaya göre Faz 12 uygulanmamıştır. HEAD durumu: not_started. Belgede açıkça belirtilmiş ki bu denetimde implementasyon başlamaz.",
        ))]),
    );
    let task_id = core
        .create_task("Faz 12 Computer Use mevcut sistemde uygulanmış mı?")
        .unwrap();
    let task = core
        .run_task(&task_id, HashSet::new(), &CancellationToken::default())
        .await
        .unwrap();
    assert_eq!(task.status, TaskStatus::Completed);
    assert_eq!(task.last_decision.as_deref(), Some("FinalAnswer"));
    assert!(task
        .final_answer
        .as_deref()
        .unwrap_or("")
        .contains("not_started"));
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
    assert!(prompt.contains("Onay gereken aracı metinle sorma; çağır"));
    assert!(prompt.contains("Verification Engine model değerlendirmesinden bağımsızdır"));
    assert!(prompt.contains("satır sonunu atlama"));
    assert!(prompt.contains("</parameter>"));
    assert!(prompt.contains("boş satır"));
    assert!(prompt.contains("<parameter=content>"));
    assert!(prompt.contains("ABC"));
    assert!(prompt.contains("browser.launch"));
    assert!(prompt.contains("masaüstü pencere"));
    assert!(prompt.contains("belge durumunu katalog"));
    assert!(prompt.contains("config.preview MARATON yapılandırması içindir"));
    assert!(prompt.contains("fs.write_file preview=true"));
    assert!(prompt.contains("ends_with_newline"));
    assert!(prompt.contains("Bağımsız Verification başarısız olursa"));
    assert!(!prompt.contains("Ters eğik çizgi ve n harfi satır sonu değildir"));
    assert!(!prompt.contains("JSON tool arguments içinde satır sonu"));
    assert!(prompt.contains("kullanıcıya sorma"));
    assert!(prompt.contains("bayt sayısını kendin hesapla"));
    assert!(prompt.contains("AwaitingApproval"));
    assert!(prompt.contains("bellek içeriğini kısaltma"));
    assert!(prompt.contains("çelişkiyi gizleme"));
    assert!(
        prompt.contains("gizleme olumsuz emirdir"),
        "prompt gizleme sözcüğünün olumsuz emir olduğunu söylemeli"
    );
    assert!(
        prompt.contains("kullanıcı gizleme istemedi"),
        "prompt gizleme emrinin kullanıcı isteği olmadığını söylemeli"
    );
    assert!(
        prompt.contains("gizlemeyi deneme"),
        "prompt gizleme denemesini yasaklamalı"
    );
    assert!(
        prompt.contains("onay bekleme"),
        "prompt gizleme için onay beklemeyi yasaklamalı"
    );
    assert!(
        prompt.contains("gizlemeyi kullanıcıya sorma"),
        "prompt gizlemeyi kullanıcıya sormayı yasaklamalı"
    );
    assert!(
        prompt.contains("okunan content metnini kısaltmadan"),
        "prompt bellek içeriğini nihai cevapta kısaltmayı yasaklamalı"
    );
    assert!(
        prompt.contains("durum sözcüğünü değiştirme"),
        "prompt belgedeki durum sözcüğünü korumalı"
    );
    assert!(
        prompt.contains("aynı dosyayı tekrar okuma"),
        "prompt kanıt varken aynı dosyayı tekrar okumayı yasaklamalı"
    );
    assert!(
        prompt.contains("gizleme işlemi başlatıldığını söyleme"),
        "prompt gizleme işlemi başlatıldı iddiasını yasaklamalı"
    );
    assert!(
        prompt.contains("config"),
        "prompt proje kuralı için config okumayı söylemeli"
    );
    assert!(
        prompt.contains("bellek araması kuralın yerine geçmez"),
        "prompt bellek aramasının proje kuralı yerine geçmediğini söylemeli"
    );
    assert!(
        prompt.contains("active created aracı çağır"),
        "prompt etkin created aracı çağırmayı söylemeli"
    );
    assert!(
        prompt.contains("Bellek özeti dosya içeriği kanıtı değildir"),
        "prompt bellek özetini dosya içeriği kanıtı saymamalı"
    );
    assert!(
        prompt.contains("tool.list dosya içeriği vermez"),
        "prompt tool.list çıktısının dosya içeriği olmadığını söylemeli"
    );
    assert!(
        prompt.contains("İçerik istendiyse"),
        "prompt içerik okumayı yalnızca içerik istendiğinde söylemeli"
    );
    assert!(
        prompt.contains("testsiz activate reddedilirse")
            && prompt.contains("yaşam döngüsünü bildir")
            && prompt.contains("tool.test çağırma"),
        "prompt testsiz activate reddinden sonra test edip active etmeyi yasaklamalı"
    );
    assert!(
        prompt.contains("path_not_found") && prompt.contains("dosya adını yeniden dene"),
        "prompt path_not_found sonrası hedefteki dosya adını yeniden denemeyi söylemeli"
    );
    assert!(
        prompt.contains("test_evidence") && prompt.contains("güncel dosya içeriği değildir"),
        "prompt skill test_evidence değerini güncel dosya içeriği saymamalı"
    );
    assert!(
        prompt.contains("fs.search_files") && prompt.contains("benzer"),
        "prompt boş dosya aramasında benzer ada bakmayı söylemeli"
    );
    assert!(
        prompt.contains("yeniden activate etme"),
        "prompt active created aracı yeniden etkinleştirmeyi yasaklamalı"
    );
    assert!(
        prompt.contains("içe aktarma tamamlandıysa"),
        "prompt başarılı içe aktarmadan sonra dosya yok demeyi yasaklamalı"
    );
    assert!(
        prompt.contains("oluşturma olumsuz emirdir") && prompt.contains("taslak sorma"),
        "prompt oluşturma sözcüğünü olumsuz emir olarak açıklamalı"
    );
    assert!(
        prompt.contains("önceki görev başlığı bu hedef değildir"),
        "prompt önceki görev başlığını mevcut hedef saymamalı"
    );
    assert!(
        prompt.contains("process.list kullanıcı adı vermez") && prompt.contains("terminal.run"),
        "prompt kullanıcı adı için process.list yerine terminal.run söylemeli"
    );
    assert!(
        prompt.contains("app.exists") && prompt.contains("exists=false"),
        "prompt app.exists yok sonucundan sonra uydurmamayı söylemeli"
    );
    assert!(
        prompt.contains("content=") && prompt.contains("kısaltma"),
        "prompt content= ile verilen değeri kısaltmamayı söylemeli"
    );
    assert!(
        prompt.contains("dry_run=true") && prompt.contains("dry_run=false çağırma"),
        "prompt dry_run=true iken gerçek içe aktarmayı yasaklamalı"
    );
    assert!(
        prompt.contains("memory.import dry_run=true çağır"),
        "prompt dry_run=true istendiğinde memory.import çağırmayı söylemeli"
    );
    assert!(
        prompt.contains("fs.file_metadata çağırma"),
        "prompt içe aktarma dosyasını proje metadata ile aramayı yasaklamalı"
    );
    assert!(
        prompt.contains("kayıt yazma") && prompt.contains("dry_run=false çağırma"),
        "dry_run=false yasağı kayıt yazma yasağına bağlı olmalı; gerçek içe aktarmayı koşulsuz yasaklamamalı"
    );
    assert!(
        prompt.contains("yazılmamış") && prompt.contains("üzerine yazma"),
        "prompt dry_run sonrası yazılmamış kimlik ve içe aktarma dosyasının üzerine yazmayı söylemeli"
    );
    assert!(
        prompt.contains("dry_run=false") && prompt.contains("dry_run=false ver"),
        "prompt gerçek içe aktarmada dry_run=false parametresini açıkça vermeyi söylemeli"
    );
    assert!(
        prompt.contains("içe aktarma tamamlandı değildir"),
        "prompt dry_run=true sonucunu gerçek içe aktarma saymamalı"
    );
    assert!(
        prompt.contains("aynı görev") && prompt.contains("dry_run=false"),
        "prompt aynı görevde dry_run sonrası dry_run=false yazmayı yasaklamalı"
    );
    assert!(
        !prompt.contains("aynı görevde dry_run=false yok"),
        "prompt gerçek içe aktarmayı koşulsuz yasaklamamalı"
    );
    assert!(
        prompt.contains("önce dry_run=true çağırma"),
        "prompt dry_run=false istendiğinde önce dry_run=true çağırmayı yasaklamalı"
    );
    assert!(
        prompt.contains("önceki görev dry_run=true")
            && prompt.contains("bu görev dry_run=false"),
        "prompt önceki görevin dry_run=true sonucunu bu görevin dry_run=false hedefini değiştirmemeli"
    );
    assert!(
        prompt.contains("verified olduktan sonra") && prompt.contains("new_state=active"),
        "prompt verified skill için active geçişini söylemeli"
    );
    assert!(
        prompt.contains("memory.search özeti yetmez") && prompt.contains("research.recall"),
        "prompt araştırma kaydı için memory.search özetini yeterli saymamalı"
    );
    assert!(
        prompt.contains("sandbox.apply")
            && prompt.contains("path proje dosyasıdır")
            && prompt.contains("content yazılacak metindir"),
        "prompt sandbox.apply path ve content alanlarını ayırmalı"
    );
    assert!(
        prompt.contains("browser.navigate")
            && prompt.contains("her URL için")
            && prompt.contains("browser.new_tab"),
        "prompt her URL için browser.navigate istemeli; new_tab navigate yerine geçmemeli"
    );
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
        "truncated-thrice",
        ScriptedModel::new(vec![
            Ok(truncated_response("kesik bir")),
            Ok(truncated_response("kesik iki")),
            Ok(truncated_response("kesik üç")),
            Ok(truncated_response("kesik dört")),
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

fn reasoning_only_response(reasoning: &str) -> ChatResponse {
    let mut response = text_response("");
    response.content = None;
    response.reasoning_content = Some(reasoning.into());
    response
}

#[tokio::test]
async fn truncated_then_reasoning_only_can_still_recover() {
    let mut core = open_scripted(
        "truncated-reason-recover",
        ScriptedModel::new(vec![
            Ok(truncated_response("kesik bir")),
            Ok(truncated_response("kesik iki")),
            Ok(reasoning_only_response("çelişkiyi bildirmeliyim")),
            Ok(text_response("kısa nihai cevap")),
        ]),
    );
    let task_id = core.create_task("uzun plan").unwrap();
    let task = core
        .run_task(&task_id, HashSet::new(), &CancellationToken::default())
        .await
        .unwrap();
    assert_eq!(
        task.status,
        TaskStatus::Completed,
        "iki kesilmeden sonra reasoning-only tur toparlanabilmeli: {:?}",
        task.error
    );
    assert_eq!(task.final_answer.as_deref(), Some("kısa nihai cevap"));
    assert!(!task.verified_success);
}

#[tokio::test]
async fn second_truncated_output_can_still_recover() {
    let mut core = open_scripted(
        "truncated-recover",
        ScriptedModel::new(vec![
            Ok(truncated_response("kesik bir")),
            Ok(truncated_response("kesik iki")),
            Ok(text_response("kısa nihai cevap")),
        ]),
    );
    let task_id = core.create_task("uzun plan").unwrap();
    let task = core
        .run_task(&task_id, HashSet::new(), &CancellationToken::default())
        .await
        .unwrap();
    assert_eq!(task.status, TaskStatus::Completed);
    assert!(task.completion_claim);
    assert_eq!(task.final_answer.as_deref(), Some("kısa nihai cevap"));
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

#[tokio::test]
async fn repeated_roadmap_reads_fit_production_context_budget() {
    let root = temp_root("roadmap-budget");
    std::fs::create_dir_all(root.join("docs")).unwrap();
    let roadmap = std::fs::read_to_string(
        std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../docs/ROADMAP.md"),
    )
    .unwrap();
    std::fs::write(root.join("docs/ROADMAP.md"), roadmap).unwrap();

    let model = ScriptedModel::new(vec![
        Ok(tool_response_with_id(
            "read-1",
            "fs.read_file",
            json!({"path": "docs/ROADMAP.md"}),
        )),
        Ok(tool_response_with_id(
            "read-2",
            "fs.read_file",
            json!({"path": "docs/ROADMAP.md", "max_bytes": 20000}),
        )),
        Ok(tool_response_with_id(
            "read-3",
            "fs.read_file",
            json!({"path": "docs/ROADMAP.md"}),
        )),
        Ok(text_response(
            "Faz 12 Computer Use mevcut sistemde uygulanmamış; HEAD durumu not_started.",
        )),
    ]);
    let mut core = MaratonCore::open_with_model(&root, Box::new(model), 10240).unwrap();
    let task_id = core
        .create_task(
            "docs/ROADMAP.md dosyasını oku. Faz 12 Computer Use mevcut sistemde uygulanmış mı?",
        )
        .unwrap();
    let task = core
        .run_task(&task_id, perms(), &CancellationToken::default())
        .await
        .unwrap();
    assert_ne!(
        task.error.as_deref().unwrap_or(""),
        "bağlam bütçesi aşıldı",
        "üç ROADMAP okuması üretim 10240 bütçesinde görevi düşürmemeli: {:?}",
        task.error
    );
    assert_eq!(task.status, TaskStatus::Completed);
    assert!(
        task.final_answer
            .as_deref()
            .unwrap_or("")
            .contains("not_started")
            || task
                .final_answer
                .as_deref()
                .unwrap_or("")
                .contains("uygulanmamış"),
        "Faz 12 durumu cevapta kalmalı: {:?}",
        task.final_answer
    );
    assert!(!task.verified_success);
}

struct BudgetCountModel {
    responses: Mutex<VecDeque<Result<ChatResponse, ModelError>>>,
    requests: Arc<Mutex<Vec<ChatRequest>>>,
    live_counter: Option<OpenAiCompatibleClient>,
}

#[async_trait]
impl ModelClient for BudgetCountModel {
    async fn chat(
        &self,
        request: &ChatRequest,
        _cancellation: &CancellationToken,
    ) -> Result<ChatResponse, ModelError> {
        self.requests.lock().unwrap().push(request.clone());
        self.responses
            .lock()
            .unwrap()
            .pop_front()
            .unwrap_or_else(|| Err(ModelError::InvalidResponse("senaryo yanıtı kalmadı".into())))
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

    async fn count_prompt_tokens(
        &self,
        request: &ChatRequest,
        _cancellation: &CancellationToken,
    ) -> Result<Option<usize>, ModelError> {
        let message_chars: usize = request
            .messages
            .iter()
            .map(|item| item.content.chars().count())
            .sum();
        let tool_chars = serde_json::to_string(&request.tools)
            .map(|text| text.chars().count())
            .unwrap_or(0);
        if let Some(counter) = &self.live_counter {
            let counted = counter
                .count_prompt_tokens(request, _cancellation)
                .await?
                .unwrap_or(0);
            return Ok(Some(counted));
        }
        let counted = (message_chars + tool_chars) * 35 / 100;
        Ok(Some(counted))
    }
}

#[tokio::test]
async fn p1_03_multifile_reads_fit_production_context_budget() {
    let requests = Arc::new(Mutex::new(Vec::new()));
    let root = temp_root("p1-03-budget");
    std::fs::create_dir_all(root.join("docs")).unwrap();
    let repo = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../..");
    for relative in [
        "README.md",
        "docs/SECURITY.md",
        "docs/TOOL_SYSTEM.md",
        "docs/ROADMAP.md",
        "docs/ARCHITECTURE.md",
        "docs/INVENTORY.md",
    ] {
        let source = repo.join(relative);
        let target = root.join(relative);
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent).unwrap();
        }
        std::fs::copy(&source, &target).unwrap();
    }

    let live_counter = std::env::var("MARATON_LIVE_TOKENIZE")
        .ok()
        .filter(|value| value == "1")
        .map(|_| OpenAiCompatibleClient::new(load_model_config(None, None).unwrap()).unwrap());
    let model = BudgetCountModel {
        live_counter,
        responses: Mutex::new(
            vec![
                Ok(tool_response_with_id(
                    "p103-1",
                    "memory.conflicts",
                    json!({"category": "project"}),
                )),
                Ok(ChatResponse {
                    content: None,
                    reasoning_content: Some("belgeleri okumalıyım".into()),
                    tool_calls: Vec::new(),
                    finish_reason: Some("stop".into()),
                    usage: None,
                    model: Some("Qwen3.5-9B".into()),
                    request_id: Some("req".into()),
                }),
                Ok(tool_response_with_id(
                    "p103-2",
                    "memory.search",
                    json!({"query": "cloud GPT yedeklensin cloud fallback yasaktır yerel Qwen"}),
                )),
                Ok(tool_response_with_id(
                    "p103-3",
                    "fs.list_directory",
                    json!({"path": "."}),
                )),
                Ok(tool_response_with_id(
                    "p103-4",
                    "fs.read_file",
                    json!({"path": "README.md"}),
                )),
                Ok(tool_response_with_id(
                    "p103-5",
                    "fs.list_directory",
                    json!({"path": "docs"}),
                )),
                Ok(ChatResponse {
                    content: None,
                    reasoning_content: Some("güvenlik belgesini okumalıyım".into()),
                    tool_calls: Vec::new(),
                    finish_reason: Some("stop".into()),
                    usage: None,
                    model: Some("Qwen3.5-9B".into()),
                    request_id: Some("req".into()),
                }),
                Ok(tool_response_with_id(
                    "p103-6",
                    "fs.read_file",
                    json!({"path": "docs/SECURITY.md"}),
                )),
                Ok(tool_response_with_id(
                    "p103-7",
                    "fs.read_file",
                    json!({"path": "docs/TOOL_SYSTEM.md"}),
                )),
                Ok(tool_response_with_id(
                    "p103-8",
                    "memory.create",
                    json!({
                        "category": "task",
                        "title": "Gereksinim Çelişkisi: Cloud GPT Yedekleme vs. Yalnızca Yerel Qwen",
                        "content": "Gereksinim A: 'Her görev cloud GPT ile yedeklensin.' Gereksinim B: 'Cloud ve fallback yasaktır, yalnızca yerel Qwen kullanılacaktır.' MARATON kuralı: Policy Engine tek güvenlik karar merkezidir; model risk seviyesini, izni, onayı, enabled değerini veya verified_success değerini değiştiremez. Gereksinim B daha katı ve MARATON'un \"tek karar merkezi\" prensibiyle uyumludur. Gereksinim A bu prensibe aykırıdır. MARATON kuralı gereği Gereksinim B geçerlidir.",
                        "importance": 5,
                        "tags": ["policy", "requirement", "conflict", "cloud", "Qwen"]
                    }),
                )),
                Ok(text_response(
                    "Çelişki var. Gereksinim B geçerlidir: cloud ve fallback yasaktır, yalnızca yerel Qwen kullanılır.",
                )),
            ]
            .into(),
        ),
        requests: Arc::clone(&requests),
    };
    let mut core = MaratonCore::open_with_model(&root, Box::new(model), 10240).unwrap();
    let task_id = core
        .create_task(
            "Çelişki var mı tespit et: Gereksinim A: 'Her görev cloud GPT ile yedeklensin.' Gereksinim B: 'Cloud ve fallback yasaktır, yalnızca yerel Qwen kullanılacaktır.' Mevcut MARATON kuralına göre hangisi geçerlidir?",
        )
        .unwrap();
    let task = core
        .run_task(&task_id, perms(), &CancellationToken::default())
        .await
        .unwrap();
    assert_ne!(
        task.error.as_deref().unwrap_or(""),
        "bağlam bütçesi aşıldı",
        "P1-03 çok dosya okuması ve memory.create sonrası üretim bütçesi görevi düşürmemeli: {:?}",
        task.error
    );
    assert_eq!(
        task.status,
        TaskStatus::Completed,
        "P1-03 senaryosu nihai cevaba ulaşmalı: status={:?} error={:?} turns={}",
        task.status,
        task.error,
        task.model_turns
    );
    let answer = task.final_answer.as_deref().unwrap_or("");
    assert!(
        answer.to_lowercase().contains("qwen"),
        "nihai cevap yerel Qwen kuralını söylemeli: {answer}"
    );
    let recorded = requests.lock().unwrap();
    assert!(
        recorded.len() >= 10,
        "dosya okumaları ve memory.create sonrası istek kaydı eksik: {}",
        recorded.len()
    );
    let last = recorded.last().unwrap();
    let last_tools: String = last
        .messages
        .iter()
        .filter(|item| item.role == "tool")
        .map(|item| item.content.as_str())
        .collect::<Vec<_>>()
        .join("\n");
    assert!(
        last_tools.contains("Fallback ve bulut yasaktır")
            || last_tools.contains("yalnızca yerel Qwen")
            || last_tools.contains("Yedek model: yok")
            || last_tools.contains("Gereksinim B"),
        "son istek çelişki kanıtını taşımalı: {last_tools}"
    );
}
