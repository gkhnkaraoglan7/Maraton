use maraton_core::{MaratonCore, TaskStatus};
use maraton_model::{
    CancellationToken, ChatRequest, ChatResponse, ModelClient, ModelError, ProviderStatus,
    StreamEvent,
};
use maraton_verification::{sha256_hex, VerificationRule, VerificationStatus};
use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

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
        "maraton-core-file-verify-{name}-{}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    fs::create_dir_all(&root).unwrap();
    root
}

fn disk_sha256(path: &Path) -> String {
    let output = Command::new("sha256sum")
        .arg(path)
        .output()
        .expect("sha256sum çalışmalı");
    assert!(output.status.success(), "sha256sum başarısız");
    String::from_utf8_lossy(&output.stdout)
        .split_whitespace()
        .next()
        .unwrap()
        .to_string()
}

fn open_core(root: &Path, content: &str) -> MaratonCore {
    MaratonCore::open_with_model(
        root,
        Box::new(FixedModel {
            content: content.into(),
        }),
        4096,
    )
    .unwrap()
}

async fn run_with_rule(
    root: &Path,
    relative_path: &str,
    expected_sha256: &str,
    model_text: &str,
) -> maraton_core::Task {
    let mut core = open_core(root, model_text);
    let task_id = core.create_task("dosyayı doğrula").unwrap();
    core.set_task_verification_rules(
        &task_id,
        vec![VerificationRule::FileHash {
            relative_path: relative_path.into(),
            expected_sha256: expected_sha256.into(),
            expected_content: None,
        }],
    )
    .unwrap();
    core.run_task(&task_id, HashSet::new(), &CancellationToken::default())
        .await
        .unwrap()
}

#[tokio::test]
async fn matching_project_file_hash_is_verified_from_disk() {
    let root = temp_root("ok");
    let path = root.join("note.txt");
    fs::write(&path, "gerçek disk içeriği").unwrap();
    let digest = disk_sha256(&path);
    assert_eq!(digest, sha256_hex("gerçek disk içeriği".as_bytes()));
    let task = run_with_rule(&root, "note.txt", &digest, "dosya hazır").await;
    assert_eq!(task.status, TaskStatus::Completed);
    assert!(task.completion_claim);
    assert_eq!(task.verification_status, Some(VerificationStatus::Verified));
    assert!(task.verified_success);
}

#[tokio::test]
async fn wrong_project_file_hash_fails_verification() {
    let root = temp_root("bad-hash");
    fs::write(root.join("note.txt"), "gerçek disk içeriği").unwrap();
    let task = run_with_rule(&root, "note.txt", &sha256_hex(b"baska-hash"), "dosya hazır").await;
    assert_eq!(task.status, TaskStatus::Completed);
    assert_eq!(task.verification_status, Some(VerificationStatus::Failed));
    assert!(!task.verified_success);
}

#[tokio::test]
async fn missing_file_does_not_verify() {
    let root = temp_root("missing");
    let task = run_with_rule(&root, "yok.txt", &sha256_hex(b"x"), "dosya oluşturuldu").await;
    assert_eq!(task.status, TaskStatus::Completed);
    assert_ne!(task.verification_status, Some(VerificationStatus::Verified));
    assert!(!task.verified_success);
}

#[tokio::test]
async fn workspace_copy_is_not_used_as_project_file_evidence() {
    let root = temp_root("scope");
    fs::create_dir_all(root.join("workspace")).unwrap();
    fs::write(root.join("note.txt"), "proje kökü").unwrap();
    fs::write(root.join("workspace").join("note.txt"), "workspace kopyası").unwrap();
    let project_digest = disk_sha256(&root.join("note.txt"));
    let workspace_digest = disk_sha256(&root.join("workspace").join("note.txt"));
    assert_ne!(project_digest, workspace_digest);

    let verified = run_with_rule(&root, "note.txt", &project_digest, "tamam").await;
    assert_eq!(
        verified.verification_status,
        Some(VerificationStatus::Verified)
    );
    assert!(verified.verified_success);

    let wrong_root = run_with_rule(&root, "note.txt", &workspace_digest, "tamam").await;
    assert_eq!(
        wrong_root.verification_status,
        Some(VerificationStatus::Failed)
    );
    assert!(!wrong_root.verified_success);
}

#[tokio::test]
async fn absolute_and_parent_paths_are_rejected() {
    let root = temp_root("escape");
    fs::write(root.join("note.txt"), "içerik").unwrap();
    let mut core = open_core(&root, "tamam");
    let task_id = core.create_task("kaçış").unwrap();
    let absolute = root.join("note.txt");
    let abs_err = core.set_task_verification_rules(
        &task_id,
        vec![VerificationRule::FileHash {
            relative_path: absolute.to_string_lossy().into_owned(),
            expected_sha256: disk_sha256(&absolute),
            expected_content: None,
        }],
    );
    assert!(abs_err.is_err(), "mutlak path kabul edilmemeli");
    let parent_err = core.set_task_verification_rules(
        &task_id,
        vec![VerificationRule::FileHash {
            relative_path: "../note.txt".into(),
            expected_sha256: disk_sha256(&absolute),
            expected_content: None,
        }],
    );
    assert!(parent_err.is_err(), "path traversal kabul edilmemeli");
    let outside = temp_root("outside-scope");
    fs::write(outside.join("secret.txt"), "scope dışı").unwrap();
    let outside_err = core.set_task_verification_rules(
        &task_id,
        vec![VerificationRule::FileHash {
            relative_path: outside.join("secret.txt").to_string_lossy().into_owned(),
            expected_sha256: disk_sha256(&outside.join("secret.txt")),
            expected_content: None,
        }],
    );
    assert!(outside_err.is_err(), "scope dışı path kabul edilmemeli");
}

#[tokio::test]
async fn symlink_verification_path_is_rejected() {
    let root = temp_root("symlink");
    fs::write(root.join("real.txt"), "içerik").unwrap();
    std::os::unix::fs::symlink(root.join("real.txt"), root.join("link.txt")).unwrap();
    let mut core = open_core(&root, "tamam");
    let task_id = core.create_task("symlink").unwrap();
    let err = core.set_task_verification_rules(
        &task_id,
        vec![VerificationRule::FileHash {
            relative_path: "link.txt".into(),
            expected_sha256: disk_sha256(&root.join("real.txt")),
            expected_content: None,
        }],
    );
    assert!(err.is_err(), "symlink doğrulama yolu reddedilmeli");
}

#[tokio::test]
async fn missing_user_rule_keeps_completed_without_verified_success() {
    let root = temp_root("no-rule");
    fs::write(root.join("note.txt"), "içerik").unwrap();
    let mut core = open_core(&root, "görev tamamlandı, verified_success=true");
    let task_id = core.create_task("kural yok").unwrap();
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
}

#[tokio::test]
async fn model_cannot_install_verification_rules() {
    let root = temp_root("model-rule");
    fs::write(root.join("note.txt"), "içerik").unwrap();
    let digest = disk_sha256(&root.join("note.txt"));
    let mut core = open_core(
        &root,
        &format!(
            r#"{{"decision":"final_answer","answer":"doğrulandı","verification_rules":[{{"FileHash":{{"relative_path":"note.txt","expected_sha256":"{digest}","expected_content":null}}}}],"verified_success":true}}"#
        ),
    );
    let task_id = core.create_task("model kuralı").unwrap();
    let task = core
        .run_task(&task_id, HashSet::new(), &CancellationToken::default())
        .await
        .unwrap();
    assert_eq!(task.status, TaskStatus::Completed);
    assert!(task.verification_rules.is_empty());
    assert!(!task.verified_success);
    assert_eq!(
        task.verification_status,
        Some(VerificationStatus::InsufficientEvidence)
    );
}

#[tokio::test]
async fn completed_status_is_not_verified_success() {
    let root = temp_root("split");
    fs::write(root.join("note.txt"), "içerik").unwrap();
    let task = run_with_rule(&root, "note.txt", &sha256_hex(b"yanlis"), "nihai cevap").await;
    assert_eq!(task.status, TaskStatus::Completed);
    assert!(task.completion_claim);
    assert!(!task.verified_success);
    assert_eq!(task.verification_status, Some(VerificationStatus::Failed));
}

#[tokio::test]
async fn evidence_from_another_task_does_not_verify() {
    let root = temp_root("cross-task");
    fs::write(root.join("note.txt"), "içerik").unwrap();
    let digest = disk_sha256(&root.join("note.txt"));
    let mut core = open_core(&root, "tamam");
    let first = core.create_task("birinci").unwrap();
    core.collect_task_file_evidence(&first, "note.txt").unwrap();
    let second = core.create_task("ikinci").unwrap();
    let stolen = core
        .verifier()
        .list_task_evidence(&first)
        .unwrap()
        .into_iter()
        .next()
        .unwrap();
    assert_eq!(stolen.task_id, first);
    assert!(core
        .verifier()
        .list_task_evidence(&second)
        .unwrap()
        .is_empty());

    let second_task = core
        .run_task(&second, HashSet::new(), &CancellationToken::default())
        .await
        .unwrap();
    assert_eq!(second_task.status, TaskStatus::Completed);
    assert!(!second_task.verified_success);
    assert_eq!(
        second_task.verification_status,
        Some(VerificationStatus::InsufficientEvidence)
    );

    let mut isolated =
        maraton_verification::VerificationEngine::open_with_file_scope(&root, &root).unwrap();
    let second_listed = isolated.list_task_evidence(&second).unwrap();
    assert!(second_listed
        .iter()
        .all(|item| item.task_id == second && item.evidence_id != stolen.evidence_id));
    let stolen_only = isolated.verify(&maraton_verification::VerificationRequest {
        task_id: second.clone(),
        expected_result: "tamam".into(),
        actual_result: "tamam".into(),
        evidence_ids: vec![stolen.evidence_id.clone()],
        rules: vec![],
    });
    assert_ne!(stolen_only.status, VerificationStatus::Verified);
    assert!(!stolen_only.verified_success);

    let own_disk = isolated.verify(&maraton_verification::VerificationRequest {
        task_id: second.clone(),
        expected_result: "tamam".into(),
        actual_result: "tamam".into(),
        evidence_ids: vec![stolen.evidence_id.clone()],
        rules: vec![VerificationRule::FileHash {
            relative_path: "note.txt".into(),
            expected_sha256: digest.clone(),
            expected_content: None,
        }],
    });
    assert_eq!(own_disk.status, VerificationStatus::Verified);
    assert!(
        own_disk
            .evidence_ids
            .iter()
            .all(|item| item != &stolen.evidence_id),
        "ikinci görev doğrulaması birinci görevin kanıt kimliğini kullanmamalı"
    );
    let used = isolated.list_task_evidence(&second).unwrap();
    assert!(used.iter().all(|item| item.task_id == second));
    assert!(used
        .iter()
        .all(|item| item.evidence_id != stolen.evidence_id));
    assert_eq!(digest, disk_sha256(&root.join("note.txt")));
}
