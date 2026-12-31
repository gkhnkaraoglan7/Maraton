use maraton_verification::{
    sha256_hex, VerificationEngine, VerificationRequest, VerificationRule, VerificationStatus,
};
use rusqlite::{params, Connection};
use std::fs;
use std::path::{Path, PathBuf};

fn temp_root(name: &str) -> PathBuf {
    let root = std::env::temp_dir().join(format!(
        "maraton-file-scope-{name}-{}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    fs::create_dir_all(&root).unwrap();
    root
}

fn evidence_db(root: &Path) -> PathBuf {
    root.join("evidence")
        .join("index")
        .join("maraton_evidence.sqlite3")
}

#[test]
fn project_scope_source_matches_opened_relative_path() {
    let root = temp_root("project-source");
    fs::write(root.join("note.txt"), "proje içeriği").unwrap();
    let mut engine = VerificationEngine::open_with_file_scope(&root, &root).unwrap();
    let evidence = engine.collect_file("task-1", "note.txt").unwrap();
    assert_eq!(evidence.source, "note.txt");
    assert_eq!(
        evidence
            .metadata
            .get("relative_path")
            .and_then(|value| value.as_str()),
        Some("note.txt")
    );
    assert_eq!(
        evidence
            .metadata
            .get("scope_root")
            .and_then(|value| value.as_str()),
        Some(root.canonicalize().unwrap().to_str().unwrap())
    );
}

#[test]
fn legacy_workspace_source_still_reverifies_without_gaining_trust() {
    let root = temp_root("legacy");
    fs::create_dir_all(root.join("workspace")).unwrap();
    fs::write(root.join("workspace").join("keep.txt"), "eski kayıt").unwrap();
    {
        let _engine = VerificationEngine::open(&root).unwrap();
    }
    let digest = sha256_hex("eski kayıt".as_bytes());
    let conn = Connection::open(evidence_db(&root)).unwrap();
    conn.execute(
        "INSERT INTO evidence (
            evidence_id, task_id, evidence_type, source, collected_at, content, content_ref,
            content_hash, metadata_json, collector_id, integrity_status, provenance
        ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
        params![
            "ev-legacy-file",
            "task-legacy",
            "file",
            "workspace/keep.txt",
            "2026-12-31T00:00:00.000Z",
            "eski kayıt",
            Option::<String>::None,
            digest,
            "{\"relative_path\":\"keep.txt\"}",
            "file-evidence-collector",
            "intact",
            "file-collector"
        ],
    )
    .unwrap();
    drop(conn);

    let mut engine = VerificationEngine::open(&root).unwrap();
    let loaded = engine.get_evidence("ev-legacy-file").unwrap();
    assert_eq!(loaded.source, "workspace/keep.txt");
    assert_eq!(loaded.content_hash, digest);
    let result = engine.verify(&VerificationRequest {
        task_id: "task-legacy".into(),
        expected_result: "dosya".into(),
        actual_result: "tamam".into(),
        evidence_ids: vec!["ev-legacy-file".into()],
        rules: vec![VerificationRule::FileHash {
            relative_path: "keep.txt".into(),
            expected_sha256: digest,
            expected_content: Some("eski kayıt".into()),
        }],
    });
    assert_eq!(result.status, VerificationStatus::Verified);
    assert!(result.verified_success);

    fs::write(root.join("workspace").join("keep.txt"), "değişti").unwrap();
    let stale = engine.verify(&VerificationRequest {
        task_id: "task-legacy".into(),
        expected_result: "dosya".into(),
        actual_result: "tamam".into(),
        evidence_ids: vec!["ev-legacy-file".into()],
        rules: vec![VerificationRule::FileHash {
            relative_path: "keep.txt".into(),
            expected_sha256: sha256_hex("eski kayıt".as_bytes()),
            expected_content: Some("eski kayıt".into()),
        }],
    });
    assert_ne!(stale.status, VerificationStatus::Verified);
    assert!(!stale.verified_success);
}

#[test]
fn forged_legacy_workspace_source_does_not_become_trusted() {
    let root = temp_root("legacy-forge");
    fs::create_dir_all(root.join("workspace")).unwrap();
    {
        let _engine = VerificationEngine::open(&root).unwrap();
    }
    let fake = "sahte";
    let conn = Connection::open(evidence_db(&root)).unwrap();
    conn.execute(
        "INSERT INTO evidence (
            evidence_id, task_id, evidence_type, source, collected_at, content, content_ref,
            content_hash, metadata_json, collector_id, integrity_status, provenance
        ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
        params![
            "ev-legacy-forged",
            "task-1",
            "file",
            "workspace/ghost.txt",
            "2026-12-31T00:00:00.000Z",
            fake,
            Option::<String>::None,
            sha256_hex(fake.as_bytes()),
            "{\"relative_path\":\"ghost.txt\"}",
            "file-evidence-collector",
            "intact",
            "file-collector"
        ],
    )
    .unwrap();
    drop(conn);
    let engine = VerificationEngine::open(&root).unwrap();
    assert!(engine.get_evidence("ev-legacy-forged").is_err());
}
