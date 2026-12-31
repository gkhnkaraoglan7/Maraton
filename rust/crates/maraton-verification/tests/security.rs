use maraton_verification::{
    sha256_hex, Evidence, EvidenceType, VerificationEngine, VerificationRequest, VerificationRule,
    VerificationStatus,
};
use std::fs;
use std::path::PathBuf;

fn temp_root(name: &str) -> PathBuf {
    let root = std::env::temp_dir().join(format!(
        "maraton-verify-sec-{name}-{}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    fs::create_dir_all(root.join("workspace")).unwrap();
    root
}

#[test]
fn fake_model_evidence_is_rejected() {
    let root = temp_root("fake");
    let mut engine = VerificationEngine::open(&root).unwrap();
    let fake = Evidence::trusted(
        "task-1",
        EvidenceType::File,
        "model",
        "model-self-report",
        "dosya oluştu",
    );
    assert!(engine.ingest_evidence(fake).is_err());
    let result = engine.verify(&VerificationRequest {
        task_id: "task-1".into(),
        expected_result: "dosya".into(),
        actual_result: "başarılı".into(),
        evidence_ids: vec![],
        rules: vec![VerificationRule::FileHash {
            relative_path: "out.txt".into(),
            expected_sha256: sha256_hex(b"x"),
            expected_content: None,
        }],
    });
    assert_ne!(result.status, VerificationStatus::Verified);
    assert!(!result.verified_success);
}

#[test]
fn duplicate_evidence_is_rejected() {
    let root = temp_root("dup");
    fs::write(root.join("workspace").join("dup.txt"), "aynı").unwrap();
    let mut engine = VerificationEngine::open(&root).unwrap();
    engine.collect_file("task-1", "dup.txt").unwrap();
    assert!(engine.collect_file("task-1", "dup.txt").is_err());
    assert_eq!(engine.list_task_evidence("task-1").unwrap().len(), 1);
}

#[test]
fn path_traversal_is_blocked() {
    let root = temp_root("traverse");
    fs::write(root.join("secret.txt"), "gizli").unwrap();
    let mut engine = VerificationEngine::open(&root).unwrap();
    assert!(engine.collect_file("task-1", "../secret.txt").is_err());
    assert!(engine.collect_file("task-1", "/etc/passwd").is_err());
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(
            root.join("secret.txt"),
            root.join("workspace").join("link.txt"),
        )
        .unwrap();
        assert!(engine.collect_file("task-1", "link.txt").is_err());
    }
}

#[test]
fn model_source_is_rejected_even_with_trusted_collector() {
    let root = temp_root("model-source");
    let mut engine = VerificationEngine::open(&root).unwrap();
    let fake = Evidence::trusted(
        "task-1",
        EvidenceType::File,
        "model",
        "file-evidence-collector",
        "dosya oluştu",
    );
    assert!(engine.ingest_evidence(fake).is_err());
}

#[test]
fn tampered_hash_breaks_integrity() {
    let root = temp_root("tamper");
    fs::write(root.join("workspace").join("t.txt"), "doğru").unwrap();
    let mut engine = VerificationEngine::open(&root).unwrap();
    let mut evidence = engine.collect_file("task-1", "t.txt").unwrap();
    evidence.content = Some("değiştirildi".into());
    evidence.content_hash = sha256_hex("doğru".as_bytes());
    assert!(engine.ingest_evidence(evidence).is_err());
}

#[test]
fn conflicting_file_hashes_do_not_verify() {
    let root = temp_root("conflict");
    fs::write(root.join("workspace").join("c.txt"), "bir").unwrap();
    let mut engine = VerificationEngine::open(&root).unwrap();
    engine.collect_file("task-1", "c.txt").unwrap();
    fs::write(root.join("workspace").join("c.txt"), "iki").unwrap();
    let second = Evidence::trusted(
        "task-1",
        EvidenceType::File,
        "workspace/c.txt",
        "file-evidence-collector",
        "iki",
    );
    engine.ingest_evidence(second).unwrap();
    let result = engine.verify(&VerificationRequest {
        task_id: "task-1".into(),
        expected_result: "dosya".into(),
        actual_result: "tamam".into(),
        evidence_ids: vec![],
        rules: vec![VerificationRule::FileHash {
            relative_path: "c.txt".into(),
            expected_sha256: sha256_hex(b"iki"),
            expected_content: None,
        }],
    });
    assert_ne!(result.status, VerificationStatus::Verified);
    assert!(!result.verified_success);
}

#[test]
fn empty_evidence_cannot_verify() {
    let root = temp_root("empty");
    let mut engine = VerificationEngine::open(&root).unwrap();
    let empty = Evidence::trusted(
        "task-1",
        EvidenceType::File,
        "workspace/empty.txt",
        "file-evidence-collector",
        "",
    );
    assert!(engine.ingest_evidence(empty).is_err());
}

#[test]
fn wrong_task_id_evidence_is_not_used() {
    let root = temp_root("wrong-task");
    fs::write(root.join("workspace").join("w.txt"), "içerik").unwrap();
    let mut engine = VerificationEngine::open(&root).unwrap();
    let evidence = engine.collect_file("other-task", "w.txt").unwrap();
    let result = engine.verify(&VerificationRequest {
        task_id: "task-1".into(),
        expected_result: "dosya".into(),
        actual_result: "tamam".into(),
        evidence_ids: vec![evidence.evidence_id],
        rules: vec![],
    });
    assert_eq!(result.status, VerificationStatus::InsufficientEvidence);
    assert!(!result.verified_success);
}

#[test]
fn verification_error_is_not_treated_as_success() {
    let root = temp_root("error-success");
    fs::create_dir_all(root.join("workspace").join("not-a-file")).unwrap();
    let mut engine = VerificationEngine::open(&root).unwrap();
    let result = engine.verify(&VerificationRequest {
        task_id: "task-1".into(),
        expected_result: "dosya".into(),
        actual_result: "verified_success=true".into(),
        evidence_ids: vec![],
        rules: vec![VerificationRule::FileHash {
            relative_path: "not-a-file".into(),
            expected_sha256: sha256_hex(b"x"),
            expected_content: None,
        }],
    });
    assert_eq!(result.status, VerificationStatus::Error);
    assert!(!result.verified_success);
    assert!(!result.evidence_sufficient);
}
