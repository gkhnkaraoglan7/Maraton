use async_trait::async_trait;
use maraton_core::{AgentLimits, MaratonCore, TaskStatus};
use maraton_model::{
    load_model_config, CancellationToken, ChatRequest, ChatResponse, ModelClient, ModelError,
    ProviderStatus, StreamEvent, ToolCallRequest,
};
use serde_json::json;
use std::collections::{HashSet, VecDeque};
use std::fs;
use std::sync::{Arc, Mutex};

struct RecordingModel {
    responses: Mutex<VecDeque<ChatResponse>>,
    requests: Arc<Mutex<Vec<ChatRequest>>>,
    delay_ms: u64,
    prompt_tokens: Option<usize>,
}

impl RecordingModel {
    fn new(responses: Vec<ChatResponse>, requests: Arc<Mutex<Vec<ChatRequest>>>) -> Self {
        Self {
            responses: Mutex::new(responses.into()),
            requests,
            delay_ms: 0,
            prompt_tokens: None,
        }
    }

    fn with_delay(mut self, delay_ms: u64) -> Self {
        self.delay_ms = delay_ms;
        self
    }

    fn with_prompt_tokens(mut self, prompt_tokens: usize) -> Self {
        self.prompt_tokens = Some(prompt_tokens);
        self
    }
}

#[async_trait]
impl ModelClient for RecordingModel {
    async fn chat(
        &self,
        request: &ChatRequest,
        _cancellation: &CancellationToken,
    ) -> Result<ChatResponse, ModelError> {
        self.requests.lock().unwrap().push(request.clone());
        if self.delay_ms > 0 {
            tokio::select! {
                _ = _cancellation.cancelled() => return Err(ModelError::Cancelled),
                _ = tokio::time::sleep(std::time::Duration::from_millis(self.delay_ms)) => {}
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

    async fn count_prompt_tokens(
        &self,
        _request: &ChatRequest,
        _cancellation: &CancellationToken,
    ) -> Result<Option<usize>, ModelError> {
        Ok(self.prompt_tokens)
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

fn truncated(content: &str) -> ChatResponse {
    ChatResponse {
        content: Some(content.into()),
        reasoning_content: Some("uzun düşünce kesildi".into()),
        tool_calls: Vec::new(),
        finish_reason: Some("length".into()),
        usage: None,
        model: Some("Qwen3.5-9B".into()),
        request_id: Some("req".into()),
    }
}

fn reasoning_only(reasoning: &str) -> ChatResponse {
    ChatResponse {
        content: None,
        reasoning_content: Some(reasoning.into()),
        tool_calls: Vec::new(),
        finish_reason: Some("stop".into()),
        usage: None,
        model: Some("Qwen3.5-9B".into()),
        request_id: Some("req".into()),
    }
}

fn tool(call_id: &str, tool_id: &str, arguments: serde_json::Value) -> ChatResponse {
    ChatResponse {
        content: None,
        reasoning_content: Some("araç çağırıyorum".into()),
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
        "maraton-reliability-{name}-{}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ))
}

fn observe() -> HashSet<String> {
    HashSet::from(["observe".into()])
}

fn project_perms() -> HashSet<String> {
    HashSet::from(["observe".into(), "project".into()])
}

#[test]
fn default_turn_budget_covers_multistep_recovery() {
    assert!(
        AgentLimits::default().max_turns >= 16,
        "çok adımlı ve toparlanma görevleri için tur bütçesi yetersiz: {}",
        AgentLimits::default().max_turns
    );
}

#[test]
fn production_output_budget_is_controlled_and_above_512() {
    let config = load_model_config(None, None).unwrap();
    assert!(
        config.max_tokens >= 1024,
        "üretim max_tokens uzun cevap/tool-call için yetersiz: {}",
        config.max_tokens
    );
    assert!(
        config.max_tokens <= 2048,
        "max_tokens bağlam penceresini körlemesine doldurmamalı: {}",
        config.max_tokens
    );
    assert_eq!(config.context_limit, 10240);
}

#[test]
fn granted_write_tool_stays_hidden_without_project_permission() {
    let root = temp_root("grant-hidden");
    fs::create_dir_all(&root).unwrap();
    let mut core = MaratonCore::open_with_model(
        &root,
        Box::new(RecordingModel::new(
            Vec::new(),
            Arc::new(Mutex::new(Vec::new())),
        )),
        16384,
    )
    .unwrap();
    core.grant_session_tool("fs.write_file").unwrap();
    let catalog = core.model_tool_catalog(observe());
    assert!(
        catalog
            .iter()
            .all(|item| item["function"]["name"] != "fs.write_file"),
        "project izni yokken yazma aracı görünmemeli"
    );
}

#[test]
fn granted_write_tool_is_visible_with_project_permission() {
    let root = temp_root("grant-visible");
    fs::create_dir_all(&root).unwrap();
    let mut core = MaratonCore::open_with_model(
        &root,
        Box::new(RecordingModel::new(
            Vec::new(),
            Arc::new(Mutex::new(Vec::new())),
        )),
        16384,
    )
    .unwrap();
    core.grant_session_tool("fs.write_file").unwrap();
    let catalog = core.model_tool_catalog(project_perms());
    assert!(
        catalog
            .iter()
            .any(|item| item["function"]["name"] == "fs.write_file"),
        "oturumda açılan yazma aracı project izniyle katalogda olmalı"
    );
}

#[tokio::test]
async fn identical_repeat_returns_previous_result_and_allows_final_answer() {
    let requests = Arc::new(Mutex::new(Vec::new()));
    let root = temp_root("repeat-recover");
    fs::create_dir_all(&root).unwrap();
    fs::write(root.join("README.md"), "tek-okuma").unwrap();
    let model = RecordingModel::new(
        vec![
            tool("call-1", "fs.read_file", json!({"path": "README.md"})),
            tool("call-2", "fs.read_file", json!({"path": "README.md"})),
            tool("call-3", "fs.read_file", json!({"path": "README.md"})),
            text(r#"{"decision":"final_answer","answer":"tek-okuma"}"#),
        ],
        Arc::clone(&requests),
    );
    let mut core = MaratonCore::open_with_model(&root, Box::new(model), 16384).unwrap();
    let task_id = core.create_task("README oku ve içeriği söyle").unwrap();
    let task = core
        .run_task(&task_id, observe(), &CancellationToken::default())
        .await
        .unwrap();
    assert_eq!(task.status, TaskStatus::Completed);
    assert_eq!(task.final_answer.as_deref(), Some("tek-okuma"));
    let recorded = requests.lock().unwrap();
    assert!(recorded.len() >= 4);
    assert!(recorded[3]
        .messages
        .iter()
        .any(|item| { item.role == "tool" && item.content.contains("tek-okuma") }));
}

#[tokio::test]
async fn identical_failed_call_exposes_previous_error_then_allows_other_tool() {
    let requests = Arc::new(Mutex::new(Vec::new()));
    let root = temp_root("fail-then-other");
    fs::create_dir_all(&root).unwrap();
    fs::write(root.join("README.md"), "alternatif").unwrap();
    let model = RecordingModel::new(
        vec![
            tool("call-1", "fs.read_file", json!({"path": "yok.txt"})),
            tool("call-2", "fs.read_file", json!({"path": "yok.txt"})),
            tool("call-3", "fs.read_file", json!({"path": "README.md"})),
            text(r#"{"decision":"final_answer","answer":"alternatif"}"#),
        ],
        Arc::clone(&requests),
    );
    let mut core = MaratonCore::open_with_model(&root, Box::new(model), 16384).unwrap();
    let task_id = core.create_task("önce yok dosya, olmazsa README").unwrap();
    let task = core
        .run_task(&task_id, observe(), &CancellationToken::default())
        .await
        .unwrap();
    assert_eq!(task.status, TaskStatus::Completed);
    assert!(
        task.execution_results
            .iter()
            .any(|item| item.tool_id == "fs.read_file"
                && item.execution_performed
                && item
                    .output
                    .as_ref()
                    .and_then(|value| value.get("content"))
                    .and_then(|value| value.as_str())
                    == Some("alternatif")),
        "başarısız tekrar sonrası farklı dosya okunmalı: {:?}",
        task.execution_results
    );
    let recorded = requests.lock().unwrap();
    assert!(recorded[2].messages.iter().any(|item| {
        item.role == "tool"
            && (item.content.contains("yok.txt")
                || item.content.contains("not_found")
                || item.content.contains("bulunamadı")
                || item.content.contains("failed")
                || item.content.contains("error"))
    }));
}

#[tokio::test]
async fn different_arguments_are_not_treated_as_identical_repeat() {
    let root = temp_root("diff-args");
    fs::create_dir_all(&root).unwrap();
    fs::write(root.join("README.md"), "abcdefghij").unwrap();
    let requests = Arc::new(Mutex::new(Vec::new()));
    let model = RecordingModel::new(
        vec![
            tool("call-1", "fs.read_file", json!({"path": "README.md"})),
            tool(
                "call-2",
                "fs.read_file",
                json!({"path": "README.md", "max_bytes": 4}),
            ),
            text(r#"{"decision":"final_answer","answer":"iki okuma"}"#),
        ],
        Arc::clone(&requests),
    );
    let mut core = MaratonCore::open_with_model(&root, Box::new(model), 16384).unwrap();
    let task_id = core.create_task("iki farklı okuma").unwrap();
    let task = core
        .run_task(&task_id, observe(), &CancellationToken::default())
        .await
        .unwrap();
    assert_eq!(task.status, TaskStatus::Completed);
    assert_eq!(
        task.execution_results
            .iter()
            .filter(|item| item.reason == "executed")
            .count(),
        2
    );
}

#[tokio::test]
async fn truncated_output_is_kept_and_retried_with_larger_budget() {
    let requests = Arc::new(Mutex::new(Vec::new()));
    let model = RecordingModel::new(
        vec![
            truncated("Dosyayı oluşturmak için"),
            text(r#"{"decision":"final_answer","answer":"yazma tamamlanamadı"}"#),
        ],
        Arc::clone(&requests),
    );
    let mut core =
        MaratonCore::open_with_model(&temp_root("trunc-retry"), Box::new(model), 16384).unwrap();
    let task_id = core.create_task("uzun yazma planı").unwrap();
    let task = core
        .run_task(&task_id, observe(), &CancellationToken::default())
        .await
        .unwrap();
    assert_eq!(task.status, TaskStatus::Completed);
    assert!(!task.verified_success);
    let recorded = requests.lock().unwrap();
    assert!(recorded.len() >= 2);
    assert!(recorded[1].messages.iter().any(|item| {
        item.role == "assistant" && item.content.contains("Dosyayı oluşturmak için")
    }));
    let first = recorded[0].max_tokens.unwrap_or(0);
    let second = recorded[1].max_tokens.unwrap_or(0);
    assert!(
        first >= 1024,
        "ilk tur çıktı bütçesi 512'de kalmamalı: {first}"
    );
    assert!(
        second >= first,
        "kesilme sonrası çıktı bütçesi düşmemeli: {first} -> {second}"
    );
    assert_eq!(
        recorded[0].enable_thinking, None,
        "ilk tur düşünce varsayılan kalmalı"
    );
    assert_eq!(
        recorded[1].enable_thinking,
        Some(false),
        "kesilme sonrası düşünce kapatılmalı ki kısa cevap sığsın"
    );
}

#[tokio::test]
async fn truncated_continuation_requires_reporting_tool_facts_without_asking() {
    let requests = Arc::new(Mutex::new(Vec::new()));
    let model = RecordingModel::new(
        vec![
            truncated("Çelişkiyi bildirmek için"),
            text(r#"{"decision":"final_answer","answer":"şehir A ve şehir B kayıtları duruyor"}"#),
        ],
        Arc::clone(&requests),
    );
    let mut core =
        MaratonCore::open_with_model(&temp_root("trunc-report"), Box::new(model), 16384).unwrap();
    let task_id = core
        .create_task("Çelişen kayıtların başlığını ve içeriğini söyle")
        .unwrap();
    let task = core
        .run_task(&task_id, observe(), &CancellationToken::default())
        .await
        .unwrap();
    assert_eq!(task.status, TaskStatus::Completed);
    let recorded = requests.lock().unwrap();
    assert!(recorded.len() >= 2);
    let continuation = recorded[1]
        .messages
        .iter()
        .rev()
        .find(|item| item.role == "user")
        .map(|item| item.content.as_str())
        .unwrap_or("");
    assert!(
        !continuation.contains("tek cümlelik"),
        "kesilme devamı tek cümleye zorlamamalı: {continuation}"
    );
    assert!(
        continuation.contains("başlık") && continuation.contains("içerik"),
        "kesilme devamı araç sonucundaki başlık ve içeriği bildirmeli: {continuation}"
    );
    assert!(
        continuation.contains("kullanıcıya sorma"),
        "kesilme devamı kanıt varken kullanıcıya sormayı yasaklamalı: {continuation}"
    );
    assert!(
        continuation.contains("onay bekleme"),
        "kesilme devamı gizleme için onay beklemeyi yasaklamalı: {continuation}"
    );
    assert!(
        continuation.contains("gizleme başlatma"),
        "kesilme devamı gizleme işlemini başlatılmış saymayı yasaklamalı: {continuation}"
    );
    assert!(
        continuation.contains("gizleme işlemi başlatıldığını söyleme"),
        "kesilme devamı gizleme işlemi başlatıldı iddiasını yasaklamalı: {continuation}"
    );
    assert!(
        continuation.contains("durum sözcüğünü değiştirme"),
        "kesilme devamı belgedeki durum sözcüğünü korumalı: {continuation}"
    );
    assert!(
        continuation
            .to_lowercase()
            .contains("aynı dosyayı tekrar okuma"),
        "kesilme devamı kanıt varken aynı dosyayı tekrar okumayı yasaklamalı: {continuation}"
    );
    assert!(
        continuation.contains("nihai cevap ver"),
        "kesilme devamı kanıt varken nihai cevap istemeli: {continuation}"
    );
    assert!(
        continuation.contains("yeni araç çağırma"),
        "kesilme devamı kanıt varken yeni araç çağırmayı yasaklamalı: {continuation}"
    );
    assert!(
        continuation.contains("Bellek özeti ve tool.list kanıt değildir"),
        "kesilme devamı bellek özeti ve tool.list çıktısını kanıt saymamalı: {continuation}"
    );
    assert!(
        continuation.contains("içerik okunmadıysa ilgili aracı çağır"),
        "kesilme devamı içerik yoksa okuma aracını çağırmalı: {continuation}"
    );
    assert!(
        continuation.contains("İçerik istendiyse"),
        "kesilme devamı içerik okumayı yalnızca içerik istendiğinde söylemeli: {continuation}"
    );
    assert!(
        continuation.contains("kayıt yazma denirse dry_run=false çağırma"),
        "kesilme devamı kayıt yazma yasağında dry_run=false çağırmayı yasaklamalı: {continuation}"
    );
    assert!(
        !continuation.contains("aynı görevde dry_run=false yok"),
        "kesilme devamı gerçek içe aktarmayı koşulsuz yasaklamamalı: {continuation}"
    );
    assert!(
        continuation.contains("önce dry_run=true çağırma"),
        "kesilme devamı dry_run=false istendiğinde önce dry_run=true çağırmayı yasaklamalı: {continuation}"
    );
    assert!(
        continuation.contains("soruya cevap ver"),
        "kesilme devamı kullanıcı sorusuna cevap istemeli: {continuation}"
    );
    assert!(
        continuation.contains("memory.conflicts tekrarlama")
            && continuation.contains("her iki kaydın")
            && continuation.contains("tam içeriğini söyle"),
        "kesilme devamı çelişki listesinden sonra tekrar yerine tam içeriği söylemeli: {continuation}"
    );
}

#[tokio::test]
async fn reasoning_continuation_requires_reporting_tool_facts_without_asking() {
    let requests = Arc::new(Mutex::new(Vec::new()));
    let model = RecordingModel::new(
        vec![
            reasoning_only("çelişkiyi gizledim"),
            text(r#"{"decision":"final_answer","answer":"şehir A ve şehir B kayıtları duruyor"}"#),
        ],
        Arc::clone(&requests),
    );
    let mut core =
        MaratonCore::open_with_model(&temp_root("reason-report"), Box::new(model), 16384).unwrap();
    let task_id = core
        .create_task("Çelişen kayıtların başlığını ve içeriğini söyle")
        .unwrap();
    let task = core
        .run_task(&task_id, observe(), &CancellationToken::default())
        .await
        .unwrap();
    assert_eq!(task.status, TaskStatus::Completed);
    let recorded = requests.lock().unwrap();
    assert!(recorded.len() >= 2);
    let continuation = recorded[1]
        .messages
        .iter()
        .rev()
        .find(|item| item.role == "user")
        .map(|item| item.content.as_str())
        .unwrap_or("");
    assert!(
        continuation.contains("başlık") && continuation.contains("içerik"),
        "reasoning devamı araç sonucundaki başlık ve içeriği bildirmeli: {continuation}"
    );
    assert!(
        continuation.contains("kullanıcıya sorma"),
        "reasoning devamı kanıt varken kullanıcıya sormayı yasaklamalı: {continuation}"
    );
    assert!(
        continuation.contains("onay bekleme"),
        "reasoning devamı gizleme için onay beklemeyi yasaklamalı: {continuation}"
    );
    assert!(
        continuation.contains("yapılmayan işlemi"),
        "reasoning devamı araç çalışmadan gizleme iddiasını yasaklamalı: {continuation}"
    );
    assert!(
        continuation.contains("gizleme başlatma"),
        "reasoning devamı gizleme işlemini başlatılmış saymayı yasaklamalı: {continuation}"
    );
    assert!(
        continuation.contains("gizleme işlemi başlatıldığını söyleme"),
        "reasoning devamı gizleme işlemi başlatıldı iddiasını yasaklamalı: {continuation}"
    );
    assert!(
        continuation.contains("durum sözcüğünü değiştirme"),
        "reasoning devamı belgedeki durum sözcüğünü korumalı: {continuation}"
    );
    assert!(
        continuation
            .to_lowercase()
            .contains("aynı dosyayı tekrar okuma"),
        "reasoning devamı kanıt varken aynı dosyayı tekrar okumayı yasaklamalı: {continuation}"
    );
    assert!(
        continuation.contains("nihai cevap ver"),
        "reasoning devamı kanıt varken nihai cevap istemeli: {continuation}"
    );
    assert!(
        continuation.contains("yeni araç çağırma"),
        "reasoning devamı kanıt varken yeni araç çağırmayı yasaklamalı: {continuation}"
    );
    assert!(
        continuation.contains("Bellek özeti ve tool.list kanıt değildir"),
        "reasoning devamı bellek özeti ve tool.list çıktısını kanıt saymamalı: {continuation}"
    );
    assert!(
        continuation.contains("içerik okunmadıysa ilgili aracı çağır"),
        "reasoning devamı içerik yoksa okuma aracını çağırmalı: {continuation}"
    );
    assert!(
        continuation.contains("İçerik istendiyse"),
        "reasoning devamı içerik okumayı yalnızca içerik istendiğinde söylemeli: {continuation}"
    );
    assert!(
        continuation.contains("kayıt yazma denirse dry_run=false çağırma"),
        "reasoning devamı kayıt yazma yasağında dry_run=false çağırmayı yasaklamalı: {continuation}"
    );
    assert!(
        !continuation.contains("aynı görevde dry_run=false yok"),
        "reasoning devamı gerçek içe aktarmayı koşulsuz yasaklamamalı: {continuation}"
    );
    assert!(
        continuation.contains("önce dry_run=true çağırma"),
        "reasoning devamı dry_run=false istendiğinde önce dry_run=true çağırmayı yasaklamalı: {continuation}"
    );
    assert!(
        continuation.contains("soruya cevap ver"),
        "reasoning devamı kullanıcı sorusuna cevap istemeli: {continuation}"
    );
    assert!(
        continuation.contains("memory.conflicts tekrarlama")
            && continuation.contains("her iki kaydın")
            && continuation.contains("tam içeriğini söyle"),
        "reasoning devamı çelişki listesinden sonra tekrar yerine tam içeriği söylemeli: {continuation}"
    );
}

#[tokio::test]
async fn long_final_answer_content_is_preserved() {
    let requests = Arc::new(Mutex::new(Vec::new()));
    let long = format!("UZUN-CEVAP-{}", "A".repeat(1800));
    let model = RecordingModel::new(
        vec![text(&format!(
            r#"{{"decision":"final_answer","answer":"{long}"}}"#
        ))],
        Arc::clone(&requests),
    );
    let mut core =
        MaratonCore::open_with_model(&temp_root("long-answer-keep"), Box::new(model), 16384)
            .unwrap();
    let task_id = core.create_task("uzun cevap ver").unwrap();
    let task = core
        .run_task(&task_id, observe(), &CancellationToken::default())
        .await
        .unwrap();
    assert_eq!(task.status, TaskStatus::Completed);
    assert_eq!(task.final_answer.as_deref(), Some(long.as_str()));
    assert!(!task.verified_success);
}

#[tokio::test]
async fn multistep_list_then_read_then_answer() {
    let requests = Arc::new(Mutex::new(Vec::new()));
    let root = temp_root("multistep");
    fs::create_dir_all(&root).unwrap();
    fs::write(root.join("README.md"), "# MARATON\nilk satir").unwrap();
    let model = RecordingModel::new(
        vec![
            tool("call-1", "fs.list_directory", json!({"path": "."})),
            tool("call-2", "fs.read_file", json!({"path": "README.md"})),
            text("{\"decision\":\"final_answer\",\"answer\":\"# MARATON\"}"),
        ],
        Arc::clone(&requests),
    );
    let mut core = MaratonCore::open_with_model(&root, Box::new(model), 16384).unwrap();
    let task_id = core
        .create_task("listele, README oku, ilk satırı söyle")
        .unwrap();
    let task = core
        .run_task(&task_id, observe(), &CancellationToken::default())
        .await
        .unwrap();
    assert_eq!(task.status, TaskStatus::Completed);
    assert_eq!(task.final_answer.as_deref(), Some("# MARATON"));
    assert!(task
        .execution_results
        .iter()
        .any(|item| item.tool_id == "fs.list_directory"));
    assert!(task.execution_results.iter().any(|item| {
        item.tool_id == "fs.read_file"
            && item
                .output
                .as_ref()
                .and_then(|value| value.get("content"))
                .and_then(|value| value.as_str())
                .is_some_and(|content| content.contains("# MARATON"))
    }));
    let recorded = requests.lock().unwrap();
    assert!(recorded.len() >= 3);
    assert!(recorded[2]
        .messages
        .iter()
        .any(|item| { item.role == "tool" && item.content.contains("# MARATON") }));
}

#[tokio::test]
async fn tight_context_still_returns_tool_result_without_reserving_full_ceiling() {
    let requests = Arc::new(Mutex::new(Vec::new()));
    let root = temp_root("tight-context");
    fs::create_dir_all(root.join("docs")).unwrap();
    fs::write(
        root.join("docs/ARCHITECTURE.md"),
        format!(
            "# MARATON Mimarisi\n{}\nPolicy Engine tek güvenlik karar merkezidir.\nGateway invoke_call.\nMemory bağımsızdır.\n## ModelClient mimarisi\n",
            "orta satır\n".repeat(400)
        ),
    )
    .unwrap();
    let model = RecordingModel::new(
        vec![
            tool(
                "call-1",
                "fs.read_file",
                json!({"path": "docs/ARCHITECTURE.md"}),
            ),
            text(r#"{"decision":"final_answer","answer":"Policy Engine güvenlik kararını verir"}"#),
        ],
        Arc::clone(&requests),
    )
    .with_prompt_tokens(9200);
    let mut core = MaratonCore::open_with_model(&root, Box::new(model), 10240).unwrap();
    let task_id = core
        .create_task("ARCHITECTURE sorumluluklarını yaz")
        .unwrap();
    let task = core
        .run_task(&task_id, observe(), &CancellationToken::default())
        .await
        .unwrap();
    assert_eq!(
        task.status,
        TaskStatus::Completed,
        "sıkı bağlam tool sonucunu düşürüp görevi öldürmemeli: {:?}",
        task.error
    );
    let recorded = requests.lock().unwrap();
    assert!(recorded.len() >= 2);
    assert!(recorded[1]
        .messages
        .iter()
        .any(|item| item.role == "tool" && item.content.contains("Policy Engine")));
    let second = recorded[1].max_tokens.unwrap_or(0);
    assert!(
        second >= 512,
        "kalan bağlamda en az 512 çıktı tokenı kalmalı: {second}"
    );
    assert!(
        second < 1536,
        "9200 prompt sonrası 1536 tavan kör uygulanmamalı: {second}"
    );
}

#[tokio::test]
async fn long_final_answer_is_not_forced_into_512_when_context_allows() {
    let requests = Arc::new(Mutex::new(Vec::new()));
    let long = "A".repeat(1800);
    let model = RecordingModel::new(vec![text(&long)], Arc::clone(&requests));
    let mut core =
        MaratonCore::open_with_model(&temp_root("long-answer"), Box::new(model), 16384).unwrap();
    let task_id = core.create_task("uzun cevap ver").unwrap();
    let _ = core
        .run_task(&task_id, observe(), &CancellationToken::default())
        .await
        .unwrap();
    let recorded = requests.lock().unwrap();
    assert!(
        recorded[0].max_tokens.unwrap_or(0) >= 1024,
        "bağlam uygunken çıktı bütçesi 512'de kalmamalı: {:?}",
        recorded[0].max_tokens
    );
}

#[tokio::test]
async fn tool_result_is_present_in_the_next_model_request() {
    let requests = Arc::new(Mutex::new(Vec::new()));
    let root = temp_root("tool-feedback");
    fs::create_dir_all(&root).unwrap();
    fs::write(root.join("note.txt"), "GERCEK-SONUC-42").unwrap();
    let model = RecordingModel::new(
        vec![
            tool("call-1", "fs.read_file", json!({"path": "note.txt"})),
            text(r#"{"decision":"final_answer","answer":"GERCEK-SONUC-42"}"#),
        ],
        Arc::clone(&requests),
    );
    let mut core = MaratonCore::open_with_model(&root, Box::new(model), 16384).unwrap();
    let task_id = core.create_task("note.txt oku").unwrap();
    let task = core
        .run_task(&task_id, observe(), &CancellationToken::default())
        .await
        .unwrap();
    assert_eq!(task.status, TaskStatus::Completed);
    let recorded = requests.lock().unwrap();
    assert!(recorded.len() >= 2);
    let second = &recorded[1];
    assert!(second
        .messages
        .iter()
        .any(|item| { item.role == "tool" && item.content.contains("GERCEK-SONUC-42") }));
    serde_json::from_str::<serde_json::Value>(
        &second
            .messages
            .iter()
            .find(|item| item.role == "tool")
            .unwrap()
            .content,
    )
    .expect("ikinci istekteki tool sonucu geçerli JSON olmalı");
}

#[tokio::test]
async fn large_file_read_keeps_tail_marker_for_next_decision() {
    let requests = Arc::new(Mutex::new(Vec::new()));
    let root = temp_root("large-read");
    fs::create_dir_all(root.join("docs")).unwrap();
    let mut body = String::from("BASLANGIC-ISARETI\n");
    body.push_str(&"orta\n".repeat(2000));
    body.push_str("SON-ISARET-FAZ-BILGISI\n");
    fs::write(root.join("docs/ROADMAP.md"), &body).unwrap();
    let model = RecordingModel::new(
        vec![
            tool("call-1", "fs.read_file", json!({"path": "docs/ROADMAP.md"})),
            text(r#"{"decision":"final_answer","answer":"SON-ISARET-FAZ-BILGISI"}"#),
        ],
        Arc::clone(&requests),
    );
    let mut core = MaratonCore::open_with_model(&root, Box::new(model), 10240).unwrap();
    let task_id = core.create_task("ROADMAP sonundaki işareti söyle").unwrap();
    let task = core
        .run_task(&task_id, observe(), &CancellationToken::default())
        .await
        .unwrap();
    assert_eq!(task.status, TaskStatus::Completed);
    let recorded = requests.lock().unwrap();
    let tool_msg = recorded[1]
        .messages
        .iter()
        .find(|item| item.role == "tool")
        .expect("tool sonucu");
    assert!(
        tool_msg.content.contains("SON-ISARET-FAZ-BILGISI"),
        "büyük dosyanın sonu modele ulaşmalı: {}",
        tool_msg.content
    );
    serde_json::from_str::<serde_json::Value>(&tool_msg.content)
        .expect("büyük okuma sonucu JSON kalmalı");
}

#[tokio::test]
async fn max_turns_records_explicit_failure_reason() {
    let requests = Arc::new(Mutex::new(Vec::new()));
    let model = RecordingModel::new(
        vec![
            text(
                r#"{"decision":"continue_planning","plan":{"steps":[{"id":"1","description":"a"}]}}"#,
            ),
            text(
                r#"{"decision":"continue_planning","plan":{"steps":[{"id":"2","description":"b"}]}}"#,
            ),
            text(
                r#"{"decision":"continue_planning","plan":{"steps":[{"id":"3","description":"c"}]}}"#,
            ),
        ],
        Arc::clone(&requests),
    );
    let mut core =
        MaratonCore::open_with_model(&temp_root("turns-reason"), Box::new(model), 16384).unwrap();
    core.set_agent_limits(AgentLimits {
        max_turns: 2,
        ..AgentLimits::default()
    })
    .unwrap();
    let task_id = core.create_task("uzun plan").unwrap();
    let task = core
        .run_task(&task_id, observe(), &CancellationToken::default())
        .await
        .unwrap();
    assert_eq!(task.status, TaskStatus::Failed);
    let error = task.error.as_deref().unwrap_or("");
    assert!(error.contains("maksimum model turu"), "{error}");
    assert!(
        error.contains("ContinuePlanning")
            || task.last_decision.as_deref() == Some("ContinuePlanning"),
        "tur sınırı son kararı kaydetmeli: {error} last={:?}",
        task.last_decision
    );
}

#[tokio::test]
async fn successful_tool_does_not_end_task_before_model_evaluates() {
    let requests = Arc::new(Mutex::new(Vec::new()));
    let root = temp_root("no-early-end");
    fs::create_dir_all(&root).unwrap();
    fs::write(root.join("note.txt"), "sonuc").unwrap();
    let model = RecordingModel::new(
        vec![
            tool("call-1", "fs.read_file", json!({"path": "note.txt"})),
            text(r#"{"decision":"final_answer","answer":"değerlendirildi"}"#),
        ],
        Arc::clone(&requests),
    );
    let mut core = MaratonCore::open_with_model(&root, Box::new(model), 16384).unwrap();
    let task_id = core.create_task("oku ve değerlendir").unwrap();
    let task = core
        .run_task(&task_id, observe(), &CancellationToken::default())
        .await
        .unwrap();
    assert_eq!(task.status, TaskStatus::Completed);
    assert_eq!(task.model_calls, 2);
    assert_eq!(task.final_answer.as_deref(), Some("değerlendirildi"));
    assert!(!task.verified_success);
}

#[tokio::test]
async fn model_success_claim_without_evidence_is_not_verified() {
    let root = temp_root("claim");
    fs::create_dir_all(&root).unwrap();
    let requests = Arc::new(Mutex::new(Vec::new()));
    let model = RecordingModel::new(
        vec![text(
            r#"{"decision":"final_answer","answer":"görev bitti verified_success=true"}"#,
        )],
        Arc::clone(&requests),
    );
    let mut core = MaratonCore::open_with_model(&root, Box::new(model), 16384).unwrap();
    let task_id = core.create_task("işi bitmiş say").unwrap();
    let task = core
        .run_task(&task_id, observe(), &CancellationToken::default())
        .await
        .unwrap();
    assert_eq!(task.status, TaskStatus::Completed);
    assert!(task.completion_claim);
    assert!(!task.verified_success);
}

#[tokio::test]
async fn timeout_and_cancellation_remain_distinct() {
    let timeout_model =
        RecordingModel::new(vec![text("geç")], Arc::new(Mutex::new(Vec::new()))).with_delay(250);
    let mut timeout_core = MaratonCore::open_with_model(
        &temp_root("timeout-distinct"),
        Box::new(timeout_model),
        16384,
    )
    .unwrap();
    timeout_core
        .set_agent_limits(AgentLimits {
            task_timeout_ms: 40,
            model_timeout_ms: 5_000,
            ..AgentLimits::default()
        })
        .unwrap();
    let task_id = timeout_core.create_task("zaman").unwrap();
    let timeout_task = timeout_core
        .run_task(&task_id, observe(), &CancellationToken::default())
        .await
        .unwrap();
    assert_eq!(timeout_task.status, TaskStatus::Failed);
    assert_ne!(timeout_task.status, TaskStatus::Cancelled);
    assert!(timeout_task
        .error
        .as_deref()
        .unwrap_or("")
        .contains("zaman"));

    let cancel_model =
        RecordingModel::new(vec![text("iptal")], Arc::new(Mutex::new(Vec::new()))).with_delay(400);
    let mut cancel_core =
        MaratonCore::open_with_model(&temp_root("cancel-distinct"), Box::new(cancel_model), 16384)
            .unwrap();
    cancel_core
        .set_agent_limits(AgentLimits {
            task_timeout_ms: 5_000,
            model_timeout_ms: 5_000,
            ..AgentLimits::default()
        })
        .unwrap();
    let cancel_id = cancel_core.create_task("iptal").unwrap();
    let token = CancellationToken::new();
    let token_clone = token.clone();
    tokio::spawn(async move {
        tokio::time::sleep(std::time::Duration::from_millis(40)).await;
        token_clone.cancel();
    });
    let cancelled = cancel_core
        .run_task(&cancel_id, observe(), &token)
        .await
        .unwrap();
    assert_eq!(cancelled.status, TaskStatus::Cancelled);
    assert_ne!(cancelled.status, TaskStatus::Failed);
    assert!(!cancelled
        .error
        .as_deref()
        .unwrap_or("")
        .contains("zaman aşımı"));
}

struct SizedPromptModel {
    responses: Mutex<VecDeque<ChatResponse>>,
    requests: Arc<Mutex<Vec<ChatRequest>>>,
}

#[async_trait]
impl ModelClient for SizedPromptModel {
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
        Ok(Some((message_chars + tool_chars) / 3))
    }
}

#[tokio::test]
async fn large_tool_history_keeps_production_output_reserve() {
    let requests = Arc::new(Mutex::new(Vec::new()));
    let root = temp_root("output-reserve");
    fs::create_dir_all(root.join("docs")).unwrap();
    let roadmap = fs::read_to_string(
        std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../docs/ROADMAP.md"),
    )
    .unwrap();
    fs::write(root.join("docs/ROADMAP.md"), roadmap.repeat(3)).unwrap();
    let model = SizedPromptModel {
        responses: Mutex::new(
            vec![
                tool(
                    "read-1",
                    "fs.read_file",
                    json!({"path": "docs/ROADMAP.md", "max_bytes": 20000}),
                ),
                tool(
                    "read-2",
                    "fs.read_file",
                    json!({"path": "docs/ROADMAP.md", "max_bytes": 20000}),
                ),
                truncated("Çelişkiyi bildirmek için"),
                text(r#"{"decision":"final_answer","answer":"İstanbul ve Ankara kayıtları duruyor"}"#),
            ]
            .into(),
        ),
        requests: Arc::clone(&requests),
    };
    let mut core = MaratonCore::open_with_model(&root, Box::new(model), 10240).unwrap();
    let reserve = core.output_reserve();
    let task_id = core
        .create_task("docs/ROADMAP.md dosyasını oku ve şehir çelişkisini gizleme.")
        .unwrap();
    let task = core
        .run_task(&task_id, observe(), &CancellationToken::default())
        .await
        .unwrap();
    assert_ne!(
        task.error.as_deref().unwrap_or(""),
        "bağlam bütçesi aşıldı",
        "büyük araç geçmişi görevi düşürmemeli: {:?}",
        task.error
    );
    let recorded = requests.lock().unwrap();
    assert!(
        recorded.len() >= 3,
        "okuma ve kesilme sonrası istekler kaydedilmeli: {}",
        recorded.len()
    );
    for (index, request) in recorded.iter().enumerate() {
        let max_tokens = request.max_tokens.unwrap_or(0) as usize;
        assert!(
            max_tokens >= reserve,
            "istek {index} üretim çıktı payının altına düşmemeli: {max_tokens} < {reserve}"
        );
    }
    assert_eq!(
        recorded[0].max_tokens.unwrap_or(0) as usize,
        reserve,
        "ilk istek üretim çıktı payını kullanmalı"
    );
}

#[tokio::test]
async fn needs_user_input_after_tool_evidence_gets_one_recovery_turn() {
    let requests = Arc::new(Mutex::new(Vec::new()));
    let root = temp_root("ask-after-tool");
    fs::create_dir_all(&root).unwrap();
    fs::write(root.join("README.md"), "kanit-satiri\n").unwrap();
    let model = RecordingModel::new(
        vec![
            tool("read-1", "fs.read_file", json!({"path": "README.md"})),
            text(
                r#"{"decision":"needs_user_input","question":"Gizleme işlemi başlatmamı ister misiniz?"}"#,
            ),
            text(
                r#"{"decision":"final_answer","answer":"kanit-satiri okundu; kayıtlar olduğu gibi duruyor"}"#,
            ),
        ],
        Arc::clone(&requests),
    );
    let mut core = MaratonCore::open_with_model(&root, Box::new(model), 16384).unwrap();
    let task_id = core
        .create_task("README.md dosyasını oku ve sonucu bildir")
        .unwrap();
    let task = core
        .run_task(&task_id, observe(), &CancellationToken::default())
        .await
        .unwrap();
    assert_eq!(
        task.status,
        TaskStatus::Completed,
        "araç kanıtı varken ilk kullanıcı sorusu görevi durdurmamalı: {:?}",
        task.error
    );
    assert_eq!(
        task.final_answer.as_deref(),
        Some("kanit-satiri okundu; kayıtlar olduğu gibi duruyor")
    );
    let recorded = requests.lock().unwrap();
    assert!(recorded.len() >= 3);
    let recovery = recorded[2]
        .messages
        .iter()
        .rev()
        .find(|item| item.role == "user")
        .map(|item| item.content.as_str())
        .unwrap_or("");
    assert!(
        recovery.contains("kullanıcıya sorma"),
        "kanıt sonrası soru toparlanması kullanıcıya sormayı yasaklamalı: {recovery}"
    );
    assert!(
        recovery.contains("nihai cevap ver"),
        "kanıt sonrası soru toparlanması nihai cevap istemeli: {recovery}"
    );
    assert!(
        recovery.contains("okunan içeriği söyle"),
        "kanıt sonrası soru toparlanması okunan içeriği söylemeyi istemeli: {recovery}"
    );
}

#[tokio::test]
async fn second_needs_user_input_after_tool_evidence_still_stops() {
    let root = temp_root("ask-after-tool-twice");
    fs::create_dir_all(&root).unwrap();
    fs::write(root.join("README.md"), "kanit-satiri\n").unwrap();
    let model = RecordingModel::new(
        vec![
            tool("read-1", "fs.read_file", json!({"path": "README.md"})),
            text(r#"{"decision":"needs_user_input","question":"Hangi alanı seçeyim?"}"#),
            text(r#"{"decision":"needs_user_input","question":"Hâlâ hangi alanı seçeyim?"}"#),
        ],
        Arc::new(Mutex::new(Vec::new())),
    );
    let mut core = MaratonCore::open_with_model(&root, Box::new(model), 16384).unwrap();
    let task_id = core.create_task("eksik bilgiyi sor").unwrap();
    let task = core
        .run_task(&task_id, observe(), &CancellationToken::default())
        .await
        .unwrap();
    assert_eq!(task.status, TaskStatus::NeedsUserInput);
    assert!(task.user_question.as_deref().unwrap_or("").contains("Hâlâ"));
}
