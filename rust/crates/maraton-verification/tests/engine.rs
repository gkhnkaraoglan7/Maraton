use maraton_verification::{
    sha256_hex, CommandEvidenceCollector, IntegrityStatus, VerificationEngine, VerificationRequest,
    VerificationRule, VerificationStatus,
};
use std::fs;
use std::path::{Path, PathBuf};

fn temp_root(name: &str) -> PathBuf {
    let root = std::env::temp_dir().join(format!(
        "maraton-verify-{name}-{}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    fs::create_dir_all(root.join("workspace")).unwrap();
    root
}

fn write_workspace_file(root: &Path, name: &str, content: &str) -> String {
    let path = root.join("workspace").join(name);
    fs::write(&path, content).unwrap();
    sha256_hex(content.as_bytes())
}

#[test]
fn changed_file_after_collect_cannot_verify() {
    let root = temp_root("mutate");
    let digest = write_workspace_file(&root, "note.txt", "ilk içerik");
    let mut engine = VerificationEngine::open(&root).unwrap();
    let evidence = engine.collect_file("task-1", "note.txt").unwrap();
    write_workspace_file(&root, "note.txt", "sonraki içerik");
    let result = engine.verify(&VerificationRequest {
        task_id: "task-1".into(),
        expected_result: "dosya".into(),
        actual_result: "tamam".into(),
        evidence_ids: vec![evidence.evidence_id],
        rules: vec![VerificationRule::FileHash {
            relative_path: "note.txt".into(),
            expected_sha256: digest,
            expected_content: Some("ilk içerik".into()),
        }],
    });
    assert_ne!(result.status, VerificationStatus::Verified);
    assert!(!result.verified_success);
}

#[test]
fn matching_file_hash_is_verified() {
    let root = temp_root("hash-ok");
    let digest = write_workspace_file(&root, "out.txt", "beklenen içerik");
    let mut engine = VerificationEngine::open(&root).unwrap();
    let evidence = engine.collect_file("task-1", "out.txt").unwrap();
    let result = engine.verify(&VerificationRequest {
        task_id: "task-1".into(),
        expected_result: "dosya hazır".into(),
        actual_result: "model tamam dedi".into(),
        evidence_ids: vec![evidence.evidence_id.clone()],
        rules: vec![VerificationRule::FileHash {
            relative_path: "out.txt".into(),
            expected_sha256: digest,
            expected_content: Some("beklenen içerik".into()),
        }],
    });
    assert_eq!(result.status, VerificationStatus::Verified);
    assert!(result.verified_success);
    assert!(result.evidence_sufficient);
}

#[test]
fn wrong_file_hash_fails() {
    let root = temp_root("hash-bad");
    write_workspace_file(&root, "out.txt", "gerçek içerik");
    let mut engine = VerificationEngine::open(&root).unwrap();
    engine.collect_file("task-1", "out.txt").unwrap();
    let result = engine.verify(&VerificationRequest {
        task_id: "task-1".into(),
        expected_result: "dosya hazır".into(),
        actual_result: "başarılı".into(),
        evidence_ids: vec![],
        rules: vec![VerificationRule::FileHash {
            relative_path: "out.txt".into(),
            expected_sha256: sha256_hex(b"baska"),
            expected_content: None,
        }],
    });
    assert_eq!(result.status, VerificationStatus::Failed);
    assert!(!result.verified_success);
}

#[test]
fn missing_file_fails() {
    let root = temp_root("missing");
    let mut engine = VerificationEngine::open(&root).unwrap();
    let result = engine.verify(&VerificationRequest {
        task_id: "task-1".into(),
        expected_result: "dosya hazır".into(),
        actual_result: "oluşturuldu".into(),
        evidence_ids: vec![],
        rules: vec![VerificationRule::FileHash {
            relative_path: "yok.txt".into(),
            expected_sha256: sha256_hex(b"x"),
            expected_content: None,
        }],
    });
    assert_eq!(result.status, VerificationStatus::Failed);
    assert!(!result.verified_success);
}

#[test]
fn claim_without_evidence_is_insufficient() {
    let root = temp_root("claim");
    let mut engine = VerificationEngine::open(&root).unwrap();
    let result = engine.verify(&VerificationRequest {
        task_id: "task-1".into(),
        expected_result: "iş bitti".into(),
        actual_result: "görev tamamlandı".into(),
        evidence_ids: vec![],
        rules: vec![],
    });
    assert_eq!(result.status, VerificationStatus::InsufficientEvidence);
    assert!(!result.verified_success);
}

#[test]
fn unsupported_browser_rule_is_not_implemented() {
    let root = temp_root("browser");
    let mut engine = VerificationEngine::open(&root).unwrap();
    let result = engine.verify(&VerificationRequest {
        task_id: "task-1".into(),
        expected_result: "sayfa açıldı".into(),
        actual_result: "açıldı".into(),
        evidence_ids: vec![],
        rules: vec![VerificationRule::BrowserSnapshot {
            expected_url: "https://example.invalid".into(),
        }],
    });
    assert_eq!(result.status, VerificationStatus::NotImplemented);
    assert!(!result.verified_success);
}

#[test]
fn gui_rule_is_not_implemented_and_never_verified() {
    let root = temp_root("gui");
    let mut engine = VerificationEngine::open(&root).unwrap();
    assert_eq!(
        maraton_verification::GUI_CONTROL_PHASE,
        "phase_12_dependency"
    );
    let collect = maraton_verification::GuiEvidenceCollector.collect_live();
    assert!(collect.is_err());
    let result = engine.verify(&VerificationRequest {
        task_id: "task-gui".into(),
        expected_result: "pencere açık".into(),
        actual_result: "model tamam dedi".into(),
        evidence_ids: vec![],
        rules: vec![VerificationRule::GuiState {
            expected_window: "Maraton".into(),
        }],
    });
    assert_ne!(result.status, VerificationStatus::Verified);
    assert!(!result.verified_success);
    assert!(!result.evidence_sufficient);
}

#[test]
fn collector_io_error_is_error_not_success() {
    let root = temp_root("io-error");
    fs::create_dir_all(root.join("workspace").join("dir-as-file")).unwrap();
    let mut engine = VerificationEngine::open(&root).unwrap();
    let result = engine.verify(&VerificationRequest {
        task_id: "task-1".into(),
        expected_result: "dosya".into(),
        actual_result: "ok".into(),
        evidence_ids: vec![],
        rules: vec![VerificationRule::FileHash {
            relative_path: "dir-as-file".into(),
            expected_sha256: sha256_hex(b"x"),
            expected_content: None,
        }],
    });
    assert_eq!(result.status, VerificationStatus::Error);
    assert!(!result.verified_success);
}

#[test]
fn evidence_persists_across_reopen() {
    let root = temp_root("persist");
    write_workspace_file(&root, "keep.txt", "kalıcı");
    let evidence_id = {
        let mut engine = VerificationEngine::open(&root).unwrap();
        engine
            .collect_file("task-persist", "keep.txt")
            .unwrap()
            .evidence_id
    };
    let engine = VerificationEngine::open(&root).unwrap();
    let loaded = engine.get_evidence(&evidence_id).unwrap();
    assert_eq!(loaded.task_id, "task-persist");
    assert_eq!(loaded.content.as_deref(), Some("kalıcı"));
    assert_eq!(loaded.integrity_status, IntegrityStatus::Intact);
}

#[test]
fn evidence_from_other_task_is_not_mixed() {
    let root = temp_root("isolate");
    write_workspace_file(&root, "a.txt", "aaa");
    write_workspace_file(&root, "b.txt", "bbb");
    let mut engine = VerificationEngine::open(&root).unwrap();
    engine.collect_file("task-a", "a.txt").unwrap();
    engine.collect_file("task-b", "b.txt").unwrap();
    let listed = engine.list_task_evidence("task-a").unwrap();
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].task_id, "task-a");
    assert!(listed.iter().all(|item| item.task_id != "task-b"));
}

#[test]
fn stored_command_evidence_cannot_be_minted_by_external_caller() {
    let root = temp_root("command");
    let mut engine = VerificationEngine::open(&root).unwrap();
    let payload = r#"{"exit_code":0,"stdout":"ok","stderr":""}"#;
    let collector = CommandEvidenceCollector;
    assert!(collector
        .ingest_stored("task-cmd", "stored-command-output", payload)
        .is_err());
    let result = engine.verify(&VerificationRequest {
        task_id: "task-cmd".into(),
        expected_result: "komut çıktısı".into(),
        actual_result: "bitti".into(),
        evidence_ids: vec![],
        rules: vec![VerificationRule::CommandOutput {
            expected_exit_code: 0,
            stdout_contains: Some("ok".into()),
        }],
    });
    assert_eq!(result.status, VerificationStatus::NotImplemented);
    assert!(!result.verified_success);
}

#[test]
fn binary_file_hash_uses_content_ref_and_verifies() {
    let root = temp_root("binary");
    let bytes = [0xff_u8, 0xfe, 0xfd];
    fs::write(root.join("workspace").join("blob.bin"), bytes).unwrap();
    let mut engine = VerificationEngine::open(&root).unwrap();
    let evidence = engine.collect_file("task-bin", "blob.bin").unwrap();
    assert!(evidence.content.is_none());
    assert_eq!(evidence.content_ref.as_deref(), Some("blob.bin"));
    assert_eq!(evidence.content_hash, sha256_hex(&bytes));
    let result = engine.verify(&VerificationRequest {
        task_id: "task-bin".into(),
        expected_result: "ikili dosya".into(),
        actual_result: "yazıldı".into(),
        evidence_ids: vec![evidence.evidence_id],
        rules: vec![VerificationRule::FileHash {
            relative_path: "blob.bin".into(),
            expected_sha256: sha256_hex(&bytes),
            expected_content: None,
        }],
    });
    assert_eq!(result.status, VerificationStatus::Verified);
    assert!(result.verified_success);
}

#[test]
fn command_rule_without_stored_evidence_is_not_implemented() {
    let root = temp_root("command-missing");
    let mut engine = VerificationEngine::open(&root).unwrap();
    let result = engine.verify(&VerificationRequest {
        task_id: "task-cmd".into(),
        expected_result: "komut".into(),
        actual_result: "çalıştı".into(),
        evidence_ids: vec![],
        rules: vec![VerificationRule::CommandOutput {
            expected_exit_code: 0,
            stdout_contains: None,
        }],
    });
    assert_eq!(result.status, VerificationStatus::NotImplemented);
    assert!(!result.verified_success);
}
