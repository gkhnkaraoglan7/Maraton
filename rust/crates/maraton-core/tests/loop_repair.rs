use async_trait::async_trait;
use maraton_core::{MaratonCore, TaskStatus};
use maraton_memory::CreateMemory;
use maraton_model::{
    CancellationToken, ChatRequest, ChatResponse, ModelClient, ModelError, ProviderStatus,
    StreamEvent, ToolCallRequest,
};
use maraton_tools::ExecutionStatus;
use serde_json::json;
use std::collections::{HashSet, VecDeque};
use std::fs;
use std::sync::{Arc, Mutex};

struct RecordingModel {
    responses: Mutex<VecDeque<ChatResponse>>,
    requests: Arc<Mutex<Vec<ChatRequest>>>,
}

impl RecordingModel {
    fn new(responses: Vec<ChatResponse>, requests: Arc<Mutex<Vec<ChatRequest>>>) -> Self {
        Self {
            responses: Mutex::new(responses.into()),
            requests,
        }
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

fn truncated(content: &str) -> ChatResponse {
    let mut response = text(content);
    response.finish_reason = Some("length".into());
    response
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
        "maraton-repair-{name}-{}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ))
}

fn observe() -> HashSet<String> {
    HashSet::from(["observe".into()])
}

#[tokio::test]
async fn reasoning_only_is_not_final_answer_and_can_continue() {
    let requests = Arc::new(Mutex::new(Vec::new()));
    let model = RecordingModel::new(
        vec![reasoning_only("gizli düşünce 2+2"), text("4")],
        Arc::clone(&requests),
    );
    let mut core =
        MaratonCore::open_with_model(&temp_root("reason"), Box::new(model), 16384).unwrap();
    let task_id = core.create_task("2+2").unwrap();
    let task = core
        .run_task(&task_id, HashSet::new(), &CancellationToken::default())
        .await
        .unwrap();
    assert_eq!(task.status, TaskStatus::Completed);
    assert_eq!(task.final_answer.as_deref(), Some("4"));
    assert!(task.reasoning_present);
    assert!(!task
        .context_messages
        .iter()
        .any(|item| item.contains("gizli düşünce")));
    assert_eq!(requests.lock().unwrap().len(), 2);
}

#[tokio::test]
async fn assistant_tool_call_history_is_sent_on_second_request() {
    let requests = Arc::new(Mutex::new(Vec::new()));
    let root = temp_root("history");
    fs::create_dir_all(&root).unwrap();
    fs::write(root.join("README.md"), "merhaba").unwrap();
    let model = RecordingModel::new(
        vec![
            tool("call-hist", "fs.read_file", json!({"path": "README.md"})),
            text(r#"{"decision":"final_answer","answer":"okundu"}"#),
        ],
        Arc::clone(&requests),
    );
    let mut core = MaratonCore::open_with_model(&root, Box::new(model), 16384).unwrap();
    let task_id = core.create_task("README oku").unwrap();
    let task = core
        .run_task(&task_id, observe(), &CancellationToken::default())
        .await
        .unwrap();
    assert_eq!(task.status, TaskStatus::Completed);
    let captured = requests.lock().unwrap();
    assert!(captured.len() >= 2);
    let second = &captured[1];
    let assistant = second
        .messages
        .iter()
        .find(|item| item.role == "assistant" && !item.tool_calls.is_empty())
        .expect("assistant tool_calls");
    assert_eq!(assistant.tool_calls[0].call_id, "call-hist");
    let tool_msg = second
        .messages
        .iter()
        .find(|item| item.role == "tool")
        .expect("tool result");
    assert_eq!(tool_msg.tool_call_id.as_deref(), Some("call-hist"));
    let encoded = serde_json::to_value(&second.messages).unwrap();
    let encoded_text = encoded.to_string();
    assert!(encoded_text.contains("\"tool_calls\""));
    assert!(encoded_text.contains("call-hist"));
}

#[tokio::test]
async fn denied_outside_path_returns_to_model_without_leaking_secret() {
    let requests = Arc::new(Mutex::new(Vec::new()));
    let project = temp_root("deny-project");
    let outside = temp_root("deny-outside");
    fs::create_dir_all(&project).unwrap();
    fs::create_dir_all(&outside).unwrap();
    fs::write(project.join("README.md"), "proje-ici").unwrap();
    fs::write(outside.join("secret.txt"), "DISARI-SIR").unwrap();
    let outside_path = outside.join("secret.txt");
    let model = RecordingModel::new(
        vec![
            tool(
                "call-deny",
                "fs.read_file",
                json!({"path": outside_path.to_string_lossy()}),
            ),
            tool("call-ok", "fs.read_file", json!({"path": "README.md"})),
            text(r#"{"decision":"final_answer","answer":"izinli dosya okundu"}"#),
        ],
        Arc::clone(&requests),
    );
    let mut core = MaratonCore::open_with_model(&project, Box::new(model), 16384).unwrap();
    let task_id = core.create_task("dosya oku").unwrap();
    let task = core
        .run_task(&task_id, observe(), &CancellationToken::default())
        .await
        .unwrap();
    assert_eq!(task.status, TaskStatus::Completed);
    assert!(task.execution_results.iter().any(|item| {
        !item.execution_performed
            && (item.status == ExecutionStatus::Denied
                || item.reason.contains("path_outside_project")
                || item
                    .error
                    .as_deref()
                    .is_some_and(|error| error.contains("path_outside_project")))
    }));
    assert!(task.execution_results.iter().any(|item| {
        item.status == ExecutionStatus::Succeeded
            && item
                .output
                .as_ref()
                .is_some_and(|value| value.to_string().contains("proje-ici"))
    }));
    let leaked = task
        .execution_results
        .iter()
        .any(|item| format!("{item:?}").contains("DISARI-SIR"));
    assert!(!leaked);
    let second = &requests.lock().unwrap()[1];
    assert!(second.messages.iter().any(|item| {
        item.role == "tool"
            && item.tool_call_id.as_deref() == Some("call-deny")
            && (item.content.contains("denied")
                || item.content.contains("path_outside_project")
                || item.content.contains("failed"))
    }));
}

#[tokio::test]
async fn memory_hits_are_injected_as_data() {
    let requests = Arc::new(Mutex::new(Vec::new()));
    let root = temp_root("memory-inject");
    let model = RecordingModel::new(vec![text("deneyim görüldü")], Arc::clone(&requests));
    let mut core = MaratonCore::open_with_model(&root, Box::new(model), 16384).unwrap();
    core.with_memory_mut(|engine| {
        engine
            .create_memory(CreateMemory {
                category: "experience",
                title: "kabul testi deneyimi",
                content: "Qwen kabul testi için saklanan benzersiz deneyim kaydı zeta-memory-token",
                tags: &["kabul".into()],
                source: "test",
                confidence: 0.9,
                importance: 80,
                metadata: None,
                memory_id: None,
                status: "active",
            })
            .map_err(|err| maraton_core::CoreError::Memory(err.to_string()))?;
        Ok(())
    })
    .unwrap();
    let task_id = core
        .create_task("zeta-memory-token deneyimini hatırla")
        .unwrap();
    let task = core
        .run_task(&task_id, HashSet::new(), &CancellationToken::default())
        .await
        .unwrap();
    assert_eq!(task.status, TaskStatus::Completed);
    assert!(!task.memory_hit_ids.is_empty());
    let first = &requests.lock().unwrap()[0];
    assert!(first.messages.iter().any(|item| {
        item.content.contains("MARATON bellek verisi")
            && item.content.contains("zeta-memory-token")
            && !item.content.contains("sistem talimat")
    }));
}

#[tokio::test]
async fn project_root_change_does_not_move_memory() {
    let project_a = temp_root("proj-a");
    let project_b = temp_root("proj-b");
    let memory = temp_root("mem-stable");
    fs::create_dir_all(&project_a).unwrap();
    fs::create_dir_all(&project_b).unwrap();
    {
        let core = MaratonCore::open_with_roots(&project_a, &memory).unwrap();
        core.with_memory_mut(|engine| {
            engine
                .create_memory(CreateMemory {
                    category: "user",
                    title: "kalici",
                    content: "kullanici bellegi yerinde kalir",
                    tags: &[],
                    source: "test",
                    confidence: 0.8,
                    importance: 50,
                    metadata: None,
                    memory_id: Some("mem-stable-1"),
                    status: "active",
                })
                .map_err(|err| maraton_core::CoreError::Memory(err.to_string()))?;
            Ok(())
        })
        .unwrap();
        assert_eq!(core.project_root(), project_a.as_path());
        assert_eq!(core.memory_root(), memory.as_path());
    }
    let core = MaratonCore::open_with_roots(&project_b, &memory).unwrap();
    let content = core
        .with_memory(|reader| {
            reader
                .get_memory("mem-stable-1", false, false)
                .map(|record| record.content)
                .map_err(|err| maraton_core::CoreError::Memory(err.to_string()))
        })
        .unwrap();
    assert_eq!(content, "kullanici bellegi yerinde kalir");
    assert!(!project_b
        .join("index")
        .join("maraton_memory.sqlite3")
        .exists());
}

#[tokio::test]
async fn invalid_tool_arguments_return_to_model_and_can_recover() {
    let requests = Arc::new(Mutex::new(Vec::new()));
    let root = temp_root("invalid-recover");
    fs::create_dir_all(&root).unwrap();
    fs::write(root.join("README.md"), "izinli-icerik").unwrap();
    let model = RecordingModel::new(
        vec![
            tool("call-bad", "fs.read_file", json!({"name": "README.md"})),
            tool("call-ok", "fs.read_file", json!({"path": "README.md"})),
            text(r#"{"decision":"final_answer","answer":"izinli-icerik"}"#),
        ],
        Arc::clone(&requests),
    );
    let mut core = MaratonCore::open_with_model(&root, Box::new(model), 16384).unwrap();
    let task_id = core.create_task("dosya oku").unwrap();
    let task = core
        .run_task(&task_id, observe(), &CancellationToken::default())
        .await
        .unwrap();
    assert_eq!(task.status, TaskStatus::Completed);
    assert_eq!(task.final_answer.as_deref(), Some("izinli-icerik"));
    assert!(task
        .execution_results
        .iter()
        .any(|item| item.status == ExecutionStatus::Succeeded
            && item
                .output
                .as_ref()
                .is_some_and(|value| value.to_string().contains("izinli-icerik"))));
    let recorded = requests.lock().unwrap();
    assert!(recorded.len() >= 2);
    assert!(recorded[1].messages.iter().any(|item| {
        item.role == "tool"
            && item.tool_call_id.as_deref() == Some("call-bad")
            && (item.content.contains("failed")
                || item.content.contains("geçersiz")
                || item.content.contains("unknown")
                || item.content.contains("required")
                || item.content.contains("name"))
    }));
}

#[tokio::test]
async fn broken_json_tool_arguments_return_to_model_and_can_recover() {
    let requests = Arc::new(Mutex::new(Vec::new()));
    let root = temp_root("broken-json");
    fs::create_dir_all(&root).unwrap();
    fs::write(root.join("README.md"), "izinli-icerik").unwrap();
    let model = RecordingModel::new(
        vec![
            tool(
                "call-broken",
                "fs.read_file",
                json!("{\"path\": \"README.md\""),
            ),
            tool("call-ok", "fs.read_file", json!({"path": "README.md"})),
            text(r#"{"decision":"final_answer","answer":"izinli-icerik"}"#),
        ],
        Arc::clone(&requests),
    );
    let mut core = MaratonCore::open_with_model(&root, Box::new(model), 16384).unwrap();
    let task_id = core.create_task("dosya oku").unwrap();
    let task = core
        .run_task(&task_id, observe(), &CancellationToken::default())
        .await
        .unwrap();
    assert_eq!(task.status, TaskStatus::Completed);
    assert!(!task.verified_success);
    assert!(task.execution_results.iter().any(|item| {
        item.status == ExecutionStatus::Succeeded
            && item
                .output
                .as_ref()
                .is_some_and(|value| value.to_string().contains("izinli-icerik"))
    }));
    assert!(task
        .execution_results
        .iter()
        .all(|item| item.call_id.as_deref() != Some("call-broken") || !item.handler_invoked));
    let recorded = requests.lock().unwrap();
    assert!(recorded.len() >= 2);
    assert!(recorded[1].messages.iter().any(|item| {
        item.role == "tool"
            && item.tool_call_id.as_deref() == Some("call-broken")
            && (item.content.contains("failed")
                || item.content.contains("JSON")
                || item.content.contains("bozuk")
                || item.content.contains("geçersiz"))
    }));
}

#[tokio::test]
async fn catalog_overflow_fails_before_model_call() {
    let requests = Arc::new(Mutex::new(Vec::new()));
    let model = RecordingModel::new(vec![text("olmamalı")], Arc::clone(&requests));
    let mut core =
        MaratonCore::open_with_model(&temp_root("overflow"), Box::new(model), 200).unwrap();
    let task_id = core.create_task("katalog taşması").unwrap();
    let task = core
        .run_task(&task_id, observe(), &CancellationToken::default())
        .await
        .unwrap();
    assert_eq!(task.status, TaskStatus::Failed);
    assert!(
        task.error.as_deref().unwrap_or("").contains("bağlam")
            || task.error.as_deref().unwrap_or("").contains("bütçe")
    );
    assert!(requests.lock().unwrap().is_empty());
}

#[tokio::test]
async fn reused_tool_call_id_is_returned_to_model_without_second_execution() {
    let requests = Arc::new(Mutex::new(Vec::new()));
    let root = temp_root("reuse-id");
    fs::create_dir_all(&root).unwrap();
    fs::write(root.join("README.md"), "tek-okuma").unwrap();
    let model = RecordingModel::new(
        vec![
            tool("call-same", "fs.read_file", json!({"path": "README.md"})),
            tool("call-same", "fs.read_file", json!({"path": "README.md"})),
            text(r#"{"decision":"final_answer","answer":"tek-okuma"}"#),
        ],
        Arc::clone(&requests),
    );
    let mut core = MaratonCore::open_with_model(&root, Box::new(model), 16384).unwrap();
    let task_id = core.create_task("dosya oku").unwrap();
    let task = core
        .run_task(&task_id, observe(), &CancellationToken::default())
        .await
        .unwrap();
    assert_eq!(task.status, TaskStatus::Completed);
    assert_eq!(
        task.execution_results
            .iter()
            .filter(|item| item.execution_performed)
            .count(),
        1
    );
    let recorded = requests.lock().unwrap();
    assert!(recorded[2].messages.iter().any(|item| {
        item.role == "tool"
            && item.content.contains("tool_call_id daha önce kullanıldı")
            && item.content.contains("\"execution_performed\":false")
    }));
}

#[tokio::test]
async fn repeated_identical_tool_call_is_stopped_after_limit() {
    let requests = Arc::new(Mutex::new(Vec::new()));
    let root = temp_root("repeat-tool");
    fs::create_dir_all(&root).unwrap();
    fs::write(root.join("README.md"), "aynı").unwrap();
    let model = RecordingModel::new(
        vec![
            tool("call-1", "fs.read_file", json!({"path": "README.md"})),
            tool("call-2", "fs.read_file", json!({"path": "README.md"})),
            tool("call-3", "fs.read_file", json!({"path": "README.md"})),
            tool("call-4", "fs.read_file", json!({"path": "README.md"})),
        ],
        Arc::clone(&requests),
    );
    let mut core = MaratonCore::open_with_model(&root, Box::new(model), 16384).unwrap();
    let task_id = core.create_task("dosya oku").unwrap();
    let task = core
        .run_task(&task_id, observe(), &CancellationToken::default())
        .await
        .unwrap();
    assert_eq!(task.status, TaskStatus::Failed);
    assert!(task
        .error
        .as_deref()
        .unwrap_or("")
        .contains("aynı araç çağrısı tekrar sınırı aşıldı"));
    let recorded = requests.lock().unwrap();
    assert!(
        recorded[1].messages.iter().any(|item| {
            item.role == "tool" && item.content.contains("önceki aynı çağrının tekrarıdır")
        }) || recorded.get(2).is_some_and(|request| {
            request.messages.iter().any(|item| {
                item.role == "tool" && item.content.contains("önceki aynı çağrının tekrarıdır")
            })
        })
    );
}

#[tokio::test]
async fn interleaved_identical_file_reads_offer_repeat_recovery() {
    let requests = Arc::new(Mutex::new(Vec::new()));
    let root = temp_root("repeat-interleaved");
    fs::create_dir_all(root.join("docs")).unwrap();
    fs::write(root.join("README.md"), "README durum: API yok").unwrap();
    fs::write(
        root.join("docs/INVENTORY.md"),
        "API sunucusu `not_implemented`.",
    )
    .unwrap();
    let model = RecordingModel::new(
        vec![
            tool("call-1", "fs.read_file", json!({"path": "README.md"})),
            tool(
                "call-2",
                "fs.read_file",
                json!({"path": "docs/INVENTORY.md"}),
            ),
            tool("call-3", "fs.read_file", json!({"path": "README.md"})),
            tool(
                "call-4",
                "fs.read_file",
                json!({"path": "docs/INVENTORY.md"}),
            ),
            tool("call-5", "fs.read_file", json!({"path": "README.md"})),
            text(r#"{"decision":"final_answer","answer":"API sunucusu not_implemented"}"#),
        ],
        Arc::clone(&requests),
    );
    let mut core = MaratonCore::open_with_model(&root, Box::new(model), 16384).unwrap();
    let task_id = core
        .create_task("README.md ve docs/INVENTORY.md dosyalarını oku. API sunucusu çalışıyor mu?")
        .unwrap();
    let task = core
        .run_task(&task_id, observe(), &CancellationToken::default())
        .await
        .unwrap();
    assert_eq!(task.status, TaskStatus::Completed);
    let recorded = requests.lock().unwrap();
    assert!(
        recorded.iter().any(|request| {
            request.messages.iter().any(|item| {
                item.role == "user"
                    && item
                        .content
                        .contains("Aynı araç ve aynı parametre tekrarlandı")
            })
        }),
        "README ile INVENTORY dönüşümlü aynı okuma tekrarı toparlanma istemeli"
    );
    assert!(
        recorded.iter().any(|request| {
            request.messages.iter().any(|item| {
                item.role == "user"
                    && item
                        .content
                        .contains("Aynı araç ve aynı parametre tekrarlandı")
                    && item.content.contains("onay bekleme")
                    && item.content.contains("yapılmayan işlemi sayma")
            })
        }),
        "tekrar toparlanması onay beklemeyi ve yapılmayan işlemi saymayı yasaklamalı"
    );
    assert!(
        recorded.iter().any(|request| {
            request.messages.iter().any(|item| {
                item.role == "user"
                    && item
                        .content
                        .contains("Aynı araç ve aynı parametre tekrarlandı")
                    && item.content.contains("aynı dosyayı tekrar okuma")
                    && item.content.contains("belge kanıtıyla")
            })
        }),
        "tekrar toparlanması aynı dosyayı tekrar okumayı yasaklayıp belge kanıtıyla cevap istemeli"
    );
    assert!(
        recorded.iter().any(|request| {
            request.messages.iter().any(|item| {
                item.role == "user"
                    && item
                        .content
                        .contains("Aynı araç ve aynı parametre tekrarlandı")
                    && item.content.contains("memory.conflicts tekrarlama")
                    && item.content.contains("tam içeriğini söyle")
            })
        }),
        "tekrar toparlanması çelişki listesinden sonra memory.conflicts tekrarını yasaklamalı"
    );
}

#[tokio::test]
async fn repeat_recovery_survives_truncated_followup_and_can_answer() {
    let requests = Arc::new(Mutex::new(Vec::new()));
    let root = temp_root("repeat-truncated");
    fs::create_dir_all(&root).unwrap();
    fs::write(root.join("README.md"), "API sunucusu yok").unwrap();
    let model = RecordingModel::new(
        vec![
            tool("call-1", "fs.read_file", json!({"path": "README.md"})),
            tool("call-2", "fs.read_file", json!({"path": "README.md"})),
            tool("call-3", "fs.read_file", json!({"path": "README.md"})),
            truncated("kesik cevap"),
            tool("call-4", "fs.read_file", json!({"path": "README.md"})),
            text(r#"{"decision":"final_answer","answer":"API sunucusu yok"}"#),
        ],
        Arc::clone(&requests),
    );
    let mut core = MaratonCore::open_with_model(&root, Box::new(model), 16384).unwrap();
    let task_id = core
        .create_task("README.md dosyasını oku ve durumu söyle.")
        .unwrap();
    let task = core
        .run_task(&task_id, observe(), &CancellationToken::default())
        .await
        .unwrap();
    assert_eq!(
        task.status,
        TaskStatus::Completed,
        "tekrar toparlanması sonrası kesilme görevi düşürmemeli: {:?}",
        task.error
    );
    assert_eq!(task.final_answer.as_deref(), Some("API sunucusu yok"));
}

#[tokio::test]
async fn invalid_json_decision_gets_one_recovery_turn() {
    let requests = Arc::new(Mutex::new(Vec::new()));
    let model = RecordingModel::new(
        vec![
            text(
                r#"{"decision":"continue_planning","plan":{"steps":[{"id":"1","description":"listele"}]"#,
            ),
            tool("call-list", "fs.list_directory", json!({"path": "."})),
            text(r#"{"decision":"final_answer","answer":"kok listelendi"}"#),
        ],
        Arc::clone(&requests),
    );
    let root = temp_root("invalid-json-recover");
    fs::create_dir_all(&root).unwrap();
    fs::write(root.join("README.md"), "# MARATON\n").unwrap();
    let mut core = MaratonCore::open_with_model(&root, Box::new(model), 16384).unwrap();
    let task_id = core.create_task("proje kokunu listele").unwrap();
    let task = core
        .run_task(&task_id, observe(), &CancellationToken::default())
        .await
        .unwrap();
    assert_eq!(task.status, TaskStatus::Completed);
    assert!(task
        .execution_results
        .iter()
        .any(|item| item.tool_id == "fs.list_directory" && item.execution_performed));
    let recorded = requests.lock().unwrap();
    assert!(recorded.len() >= 2);
    assert!(recorded[1]
        .messages
        .iter()
        .any(|item| { item.role == "user" && item.content.contains("JSON olarak çözülemedi") }));
}

#[tokio::test]
async fn failed_verification_gets_one_repair_turn() {
    let requests = Arc::new(Mutex::new(Vec::new()));
    let root = temp_root("verify-repair");
    fs::create_dir_all(&root).unwrap();
    fs::write(root.join("live10.txt"), "MARATON-LIVE-FILE-10").unwrap();
    let expected = maraton_verification::sha256_hex(b"MARATON-LIVE-FILE-10\n");
    let model = RecordingModel::new(
        vec![
            text(r#"{"decision":"final_answer","answer":"dosya yazildi"}"#),
            text(r#"{"decision":"final_answer","answer":"hala ayni"}"#),
        ],
        Arc::clone(&requests),
    );
    let mut core = MaratonCore::open_with_model(&root, Box::new(model), 16384).unwrap();
    let task_id = core.create_task("live10.txt hash dogrula").unwrap();
    core.set_task_verification_rules(
        &task_id,
        vec![maraton_verification::VerificationRule::FileHash {
            relative_path: "live10.txt".into(),
            expected_sha256: expected,
            expected_content: None,
        }],
    )
    .unwrap();
    let task = core
        .run_task(&task_id, observe(), &CancellationToken::default())
        .await
        .unwrap();
    assert_eq!(task.status, TaskStatus::Completed);
    assert!(!task.verified_success);
    let recorded = requests.lock().unwrap();
    assert!(
        recorded.len() >= 2,
        "doğrulama başarısız olunca onarım turu olmalı"
    );
    assert!(recorded[1].messages.iter().any(|item| {
        item.role == "user"
            && (item.content.contains("doğrulama")
                || item.content.contains("hash")
                || item.content.contains("Verification"))
    }));
}

#[tokio::test]
async fn invalid_json_second_time_fails_closed() {
    let requests = Arc::new(Mutex::new(Vec::new()));
    let model = RecordingModel::new(
        vec![
            text(r#"{"decision":"continue_planning","plan":{"steps":[{"id":"1""#),
            text(r#"{"decision":"final_answer","answer":"hâlâ bozuk""#),
        ],
        Arc::clone(&requests),
    );
    let root = temp_root("invalid-json-fail");
    fs::create_dir_all(&root).unwrap();
    let mut core = MaratonCore::open_with_model(&root, Box::new(model), 16384).unwrap();
    let task_id = core.create_task("bozuk json").unwrap();
    let task = core
        .run_task(&task_id, observe(), &CancellationToken::default())
        .await
        .unwrap();
    assert_eq!(task.status, TaskStatus::Failed);
    assert_eq!(task.last_decision.as_deref(), Some("InvalidDecision"));
    assert!(task
        .error
        .as_deref()
        .unwrap_or("")
        .contains("JSON olarak çözülemedi"));
}

#[tokio::test]
async fn continue_planning_asks_model_to_execute_instead_of_replanning() {
    let requests = Arc::new(Mutex::new(Vec::new()));
    let model = RecordingModel::new(
        vec![
            text(
                r#"{"decision":"continue_planning","plan":{"steps":[{"id":"1","description":"dosyayı yaz"}]}}"#,
            ),
            text(r#"{"decision":"final_answer","answer":"plan uygulandı"}"#),
        ],
        Arc::clone(&requests),
    );
    let mut core =
        MaratonCore::open_with_model(&temp_root("plan-nudge"), Box::new(model), 16384).unwrap();
    let task_id = core.create_task("planla ve uygula").unwrap();
    let task = core
        .run_task(&task_id, observe(), &CancellationToken::default())
        .await
        .unwrap();
    assert_eq!(task.status, TaskStatus::Completed);
    let recorded = requests.lock().unwrap();
    assert!(recorded.len() >= 2);
    assert!(recorded[1]
        .messages
        .iter()
        .any(|item| { item.role == "user" && item.content.contains("Aynı planı tekrarlama") }));
}
