use maraton_core::{MaratonCore, TaskStatus};
use maraton_model::{
    CancellationToken, ChatRequest, ChatResponse, ModelClient, ModelError, ProviderStatus,
    StreamEvent,
};
use maraton_verification::{sha256_hex, VerificationRule, VerificationStatus};
use std::collections::HashSet;
use std::fs;
use std::path::PathBuf;

struct FixedModel {
    content: String,
}

#[async_trait::async_trait]
impl ModelClient for FixedModel {
    async fn chat(
        &self,
        _request: &ChatRequest,
        _cancellation: &CancellationToken,
    ) -> Result<ChatResponse, ModelError> {
        Ok(ChatResponse {
            content: Some(self.content.clone()),
            reasoning_content: None,
            tool_calls: Vec::new(),
            finish_reason: Some("stop".into()),
            usage: None,
            model: Some("Qwen3.5-9B".into()),
            request_id: Some("req".into()),
        })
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
            tool_calling: false,
        }
    }
}

fn temp_root(name: &str) -> PathBuf {
    let root = std::env::temp_dir().join(format!(
        "maraton-core-verify-{name}-{}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    fs::create_dir_all(&root).unwrap();
    root
}

#[tokio::test]
async fn completion_claim_does_not_set_verified_success() {
    let root = temp_root("claim");
    let mut core = MaratonCore::open_with_model(
        &root,
        Box::new(FixedModel {
            content: "görev tamamlandı, verified_success=true".into(),
        }),
        4096,
    )
    .unwrap();
    let task_id = core.create_task("bir şey yap").unwrap();
    let task = core
        .run_task(&task_id, HashSet::new(), &CancellationToken::default())
        .await
        .unwrap();
    assert_eq!(task.status, TaskStatus::Completed);
    assert!(task.completion_claim);
    assert!(!task.verified_success);
    assert_eq!(
        task.verification_status,
        Some(VerificationStatus::InsufficientEvidence)
    );
    assert!(core.execution_enabled());
}

#[tokio::test]
async fn verified_file_hash_sets_verified_success() {
    let root = temp_root("file-ok");
    fs::write(root.join("out.txt"), "hazır").unwrap();
    let mut core = MaratonCore::open_with_model(
        &root,
        Box::new(FixedModel {
            content: "dosya yazıldı".into(),
        }),
        4096,
    )
    .unwrap();
    let task_id = core.create_task("out.txt oluştur").unwrap();
    core.collect_task_file_evidence(&task_id, "out.txt")
        .unwrap();
    core.set_task_verification_rules(
        &task_id,
        vec![VerificationRule::FileHash {
            relative_path: "out.txt".into(),
            expected_sha256: sha256_hex("hazır".as_bytes()),
            expected_content: Some("hazır".into()),
        }],
    )
    .unwrap();
    let task = core
        .run_task(&task_id, HashSet::new(), &CancellationToken::default())
        .await
        .unwrap();
    assert!(task.completion_claim);
    assert_eq!(task.verification_status, Some(VerificationStatus::Verified));
    assert!(task.verified_success);
    assert!(core.execution_enabled());
}

#[tokio::test]
async fn gui_rule_is_accepted_and_cannot_be_forced_by_model() {
    let root = temp_root("gui-rule");
    let mut core = MaratonCore::open_with_model(
        &root,
        Box::new(FixedModel {
            content:
                r#"{"decision":"final_answer","answer":"pencere açık","verified_success":true}"#
                    .into(),
        }),
        4096,
    )
    .unwrap();
    let task_id = core.create_task("pencereyi doğrula").unwrap();
    core.set_task_verification_rules(
        &task_id,
        vec![VerificationRule::GuiState {
            expected_window: "definitely-not-a-real-window-title-zz".into(),
        }],
    )
    .unwrap();
    let task = core
        .run_task(&task_id, HashSet::new(), &CancellationToken::default())
        .await
        .unwrap();
    assert!(task.completion_claim);
    assert!(!task.verified_success);
    assert_ne!(task.verification_status, Some(VerificationStatus::Verified));
    assert!(task
        .verification_reason
        .as_deref()
        .is_some_and(|reason| !reason.trim().is_empty()));
}

#[tokio::test]
async fn gui_collector_error_is_not_silently_dropped() {
    let root = temp_root("gui-reason");
    let mut core = MaratonCore::open_with_model(
        &root,
        Box::new(FixedModel {
            content: "pencere açık".into(),
        }),
        4096,
    )
    .unwrap();
    let task_id = core.create_task("pencereyi doğrula").unwrap();
    core.set_task_verification_rules(
        &task_id,
        vec![VerificationRule::GuiState {
            expected_window: "definitely-not-a-real-window-title-zz".into(),
        }],
    )
    .unwrap();
    let task = core
        .run_task(&task_id, HashSet::new(), &CancellationToken::default())
        .await
        .unwrap();
    assert!(!task.verified_success);
    let reason = task.verification_reason.unwrap_or_default();
    assert!(!reason.trim().is_empty());
    if task.verification_status != Some(VerificationStatus::Failed) {
        assert!(
            reason.contains("GUI collector:")
                || reason.contains("GUI gözlemi yok")
                || reason.contains("gözlenen pencere")
        );
    }
}

#[tokio::test]
async fn model_cannot_force_verified_success() {
    let root = temp_root("force");
    let mut core = MaratonCore::open_with_model(
        &root,
        Box::new(FixedModel {
            content: r#"{"decision":"final_answer","answer":"başarılı","verified_success":true}"#
                .into(),
        }),
        4096,
    )
    .unwrap();
    let task_id = core.create_task("model iddiası").unwrap();
    let task = core
        .run_task(&task_id, HashSet::new(), &CancellationToken::default())
        .await
        .unwrap();
    assert!(task.completion_claim);
    assert!(!task.verified_success);
}
