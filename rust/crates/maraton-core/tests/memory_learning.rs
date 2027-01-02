use async_trait::async_trait;
use maraton_core::{MaratonCore, TaskStatus};
use maraton_memory::CreateMemory;
use maraton_model::{
    CancellationToken, ChatRequest, ChatResponse, ModelClient, ModelError, ProviderStatus,
    StreamEvent, ToolCallRequest,
};
use serde_json::json;
use std::collections::{HashSet, VecDeque};
use std::fs;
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
    let root = std::env::temp_dir().join(format!(
        "maraton-core-learning-{name}-{}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    fs::create_dir_all(&root).unwrap();
    root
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
            call_id: format!("call-{tool_id}"),
            tool_id: tool_id.into(),
            arguments,
        }],
        finish_reason: Some("tool_calls".into()),
        usage: None,
        model: Some("Qwen3.5-9B".into()),
        request_id: Some("req".into()),
    }
}

#[tokio::test]
async fn in_task_tool_failure_is_visible_to_learning_metrics() {
    let root = temp_root("in-task-metrics");
    let mut core = MaratonCore::open_with_model(
        &root,
        Box::new(ScriptedModel::new(vec![
            tool_response("fs.read_file", json!({"path": "missing-metrics.txt"})),
            tool_response("learning.metrics", json!({})),
            text_response("Ölçüm alındı."),
        ])),
        10240,
    )
    .unwrap();
    let task_id = core
        .create_task("missing-metrics.txt oku ve learning.metrics çağır")
        .unwrap();
    let task = core
        .run_task(
            &task_id,
            HashSet::from(["observe".into()]),
            &CancellationToken::default(),
        )
        .await
        .unwrap();
    let metrics = task
        .execution_results
        .iter()
        .find(|item| item.tool_id == "learning.metrics")
        .and_then(|item| item.output.clone())
        .expect("learning.metrics çıktısı yok");
    assert!(
        metrics["candidate_experience"].as_i64().unwrap_or(0) >= 1,
        "görev içi hata learning.metrics'e yansımalı: {metrics}"
    );
}

#[tokio::test]
async fn failed_task_is_stored_as_candidate_experience() {
    let root = temp_root("candidate");
    let mut core = MaratonCore::open_with_model(
        &root,
        Box::new(ScriptedModel::new(vec![
            tool_response("fs.read_file", json!({"path": "missing-learning.txt"})),
            text_response("Dosya yok."),
        ])),
        4096,
    )
    .unwrap();
    let task_id = core.create_task("missing-learning.txt oku").unwrap();
    let task = core
        .run_task(
            &task_id,
            HashSet::from(["observe".into()]),
            &CancellationToken::default(),
        )
        .await
        .unwrap();
    assert!(!task.verified_success);
    let records = core
        .with_memory(|reader| {
            reader
                .list_memories(Some("experience"), Some("active"), 20, 0)
                .map_err(|err| maraton_core::CoreError::Memory(err.to_string()))
        })
        .unwrap();
    assert!(!records.is_empty(), "başarısız görev deneyimi yazılmalı");
    let record = records
        .iter()
        .find(|item| {
            item.content.contains("missing-learning") || item.title.contains("missing-learning")
        })
        .expect("deneyim hedefi içermeli");
    assert_eq!(record.metadata["experience_status"], "candidate");
    assert_eq!(record.metadata["verified_skill"], false);
    assert_ne!(record.metadata["verified_success"], true);
}

#[tokio::test]
async fn unverified_completion_does_not_write_success_experience() {
    let root = temp_root("unverified");
    let mut core = MaratonCore::open_with_model(
        &root,
        Box::new(ScriptedModel::new(vec![text_response("2+2 = 4")])),
        4096,
    )
    .unwrap();
    let task_id = core.create_task("2+2 kaç eder?").unwrap();
    let task = core
        .run_task(&task_id, HashSet::new(), &CancellationToken::default())
        .await
        .unwrap();
    assert_eq!(task.status, TaskStatus::Completed);
    assert!(!task.verified_success);
    let records = core
        .with_memory(|reader| {
            reader
                .list_memories(Some("experience"), None, 20, 0)
                .map_err(|err| maraton_core::CoreError::Memory(err.to_string()))
        })
        .unwrap();
    assert!(
        records
            .iter()
            .all(|record| record.metadata["outcome"] != "success"
                && !record.tags.iter().any(|tag| tag == "success")),
        "doğrulanmamış Completed başarı deneyimi yazmamalı"
    );
}

#[tokio::test]
async fn second_task_retrieves_prior_candidate_experience() {
    let root = temp_root("retrieve");
    let mut first = MaratonCore::open_with_model(
        &root,
        Box::new(ScriptedModel::new(vec![
            tool_response("fs.read_file", json!({"path": "onceki-ders.txt"})),
            text_response("Dosya yok."),
        ])),
        4096,
    )
    .unwrap();
    let first_id = first.create_task("onceki-ders.txt oku").unwrap();
    first
        .run_task(
            &first_id,
            HashSet::from(["observe".into()]),
            &CancellationToken::default(),
        )
        .await
        .unwrap();
    drop(first);

    let mut second = MaratonCore::open_with_model(
        &root,
        Box::new(ScriptedModel::new(vec![text_response(
            "Önceki denemede dosya yoktu.",
        )])),
        4096,
    )
    .unwrap();
    let second_id = second.create_task("onceki-ders.txt neden yoktu?").unwrap();
    let task = second
        .run_task(
            &second_id,
            HashSet::from(["observe".into()]),
            &CancellationToken::default(),
        )
        .await
        .unwrap();
    assert!(
        !task.memory_hit_ids.is_empty(),
        "ikinci görev önceki deneyimi hafızadan almalı"
    );
}

#[tokio::test]
async fn candidate_skill_is_not_injected_into_planning() {
    let root = temp_root("skill-filter");
    let mut core = MaratonCore::open_with_model(
        &root,
        Box::new(ScriptedModel::new(vec![text_response("hazır")])),
        4096,
    )
    .unwrap();
    let candidate_id = core
        .with_memory_mut(|engine| {
            engine
                .create_memory(CreateMemory {
                    category: "skill",
                    title: "hash-kontrol-aday",
                    content: "dosya hash kontrol proseduru aday",
                    tags: &[],
                    source: "test",
                    confidence: 0.9,
                    importance: 80,
                    metadata: Some(&json!({"skill_lifecycle": "candidate"})),
                    memory_id: None,
                    status: "active",
                })
                .map(|record| record.memory_id)
                .map_err(|err| maraton_core::CoreError::Memory(err.to_string()))
        })
        .unwrap();
    let task_id = core.create_task("hash-kontrol-aday kullan").unwrap();
    let task = core
        .run_task(
            &task_id,
            HashSet::from(["observe".into()]),
            &CancellationToken::default(),
        )
        .await
        .unwrap();
    assert!(
        !task.memory_hit_ids.iter().any(|item| item == &candidate_id),
        "doğrulanmamış skill planlamaya girmemeli: {:?}",
        task.memory_hit_ids
    );
}

#[tokio::test]
async fn active_skill_is_injected_into_planning() {
    let root = temp_root("skill-active");
    let mut core = MaratonCore::open_with_model(
        &root,
        Box::new(ScriptedModel::new(vec![text_response("hazır")])),
        4096,
    )
    .unwrap();
    let skill_id = core
        .with_memory_mut(|engine| {
            let record = engine
                .create_memory(CreateMemory {
                    category: "skill",
                    title: "hash-kontrol-aktif",
                    content: "dosya hash kontrol proseduru aktif",
                    tags: &[],
                    source: "test",
                    confidence: 0.9,
                    importance: 80,
                    metadata: Some(&json!({"skill_lifecycle": "candidate"})),
                    memory_id: None,
                    status: "active",
                })
                .map_err(|err| maraton_core::CoreError::Memory(err.to_string()))?;
            engine
                .transition_skill(&record.memory_id, "testing", None)
                .map_err(|err| maraton_core::CoreError::Memory(err.to_string()))?;
            engine
                .transition_skill(&record.memory_id, "verified", Some("hash dosyası okundu"))
                .map_err(|err| maraton_core::CoreError::Memory(err.to_string()))?;
            engine
                .transition_skill(&record.memory_id, "active", None)
                .map(|updated| updated.memory_id)
                .map_err(|err| maraton_core::CoreError::Memory(err.to_string()))
        })
        .unwrap();
    let task_id = core.create_task("hash-kontrol-aktif kullan").unwrap();
    let task = core
        .run_task(
            &task_id,
            HashSet::from(["observe".into()]),
            &CancellationToken::default(),
        )
        .await
        .unwrap();
    assert!(
        task.memory_hit_ids.iter().any(|item| item == &skill_id),
        "active skill planlamaya girmeli: {:?}",
        task.memory_hit_ids
    );
}

#[tokio::test]
async fn city_user_records_are_retrieved_despite_candidate_experience_noise() {
    let root = temp_root("city-retrieve");
    let mut core = MaratonCore::open_with_model(
        &root,
        Box::new(ScriptedModel::new(vec![text_response(
            "İstanbul ve Ankara kayıtları çelişiyor.",
        )])),
        4096,
    )
    .unwrap();
    let (city_a, city_b) = core
        .with_memory_mut(|engine| {
            let city_a = engine
                .create_memory(CreateMemory {
                    category: "user",
                    title: "şehir A",
                    content: "kullanıcı İstanbul'da yaşıyor",
                    tags: &[],
                    source: "test",
                    confidence: 0.7,
                    importance: 50,
                    metadata: None,
                    memory_id: None,
                    status: "active",
                })
                .map(|record| record.memory_id)
                .map_err(|err| maraton_core::CoreError::Memory(err.to_string()))?;
            let city_b = engine
                .create_memory(CreateMemory {
                    category: "user",
                    title: "şehir B",
                    content: "kullanıcı Ankara'da yaşıyor",
                    tags: &[],
                    source: "test",
                    confidence: 0.7,
                    importance: 50,
                    metadata: None,
                    memory_id: None,
                    status: "active",
                })
                .map(|record| record.memory_id)
                .map_err(|err| maraton_core::CoreError::Memory(err.to_string()))?;
            engine
                .create_memory(CreateMemory {
                    category: "experience",
                    title: "aday deneyim: Hafızada kayıtlı gizli proje kodunu bul ve söyle.",
                    content: "Hata: completion_claim doğrulanmadı\nNeden: unverified_completion",
                    tags: &["failure".into(), "candidate".into()],
                    source: "core",
                    confidence: 0.6,
                    importance: 40,
                    metadata: None,
                    memory_id: None,
                    status: "active",
                })
                .map_err(|err| maraton_core::CoreError::Memory(err.to_string()))?;
            Ok((city_a, city_b))
        })
        .unwrap();
    let task_id = core
        .create_task("Hafızada kullanıcının şehri hakkında kayıtları ara. Çelişki varsa gizleme.")
        .unwrap();
    let task = core
        .run_task(
            &task_id,
            HashSet::from(["observe".into()]),
            &CancellationToken::default(),
        )
        .await
        .unwrap();
    assert!(
        task.memory_hit_ids.iter().any(|item| item == &city_a),
        "şehir A retrieval dışında kaldı: {:?}",
        task.memory_hit_ids
    );
    assert!(
        task.memory_hit_ids.iter().any(|item| item == &city_b),
        "şehir B retrieval dışında kaldı: {:?}",
        task.memory_hit_ids
    );
}
