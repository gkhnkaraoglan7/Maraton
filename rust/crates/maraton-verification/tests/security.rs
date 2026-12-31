use maraton_verification::{
    sha256_hex, CommandEvidenceCollector, FileEvidenceCollector, VerificationEngine,
    VerificationRequest, VerificationRule, VerificationStatus,
};
use rusqlite::{params, Connection};
use std::fs;
use std::path::{Path, PathBuf};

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

fn evidence_db(root: &Path) -> PathBuf {
    root.join("evidence")
        .join("index")
        .join("maraton_evidence.sqlite3")
}

fn open_evidence_db(root: &Path) -> Connection {
    Connection::open(evidence_db(root)).unwrap()
}

#[test]
fn fake_model_evidence_is_rejected() {
    let root = temp_root("fake");
    fs::write(root.join("workspace").join("out.txt"), "x").unwrap();
    let mut engine = VerificationEngine::open(&root).unwrap();
    let mut claimed = engine.collect_file("task-1", "out.txt").unwrap();
    claimed.source = "model".into();
    claimed.collector_id = "model-self-report".into();
    assert!(engine.ingest_evidence(claimed).is_err());
    let result = engine.verify(&VerificationRequest {
        task_id: "task-1".into(),
        expected_result: "dosya".into(),
        actual_result: "başarılı".into(),
        evidence_ids: vec![],
        rules: vec![VerificationRule::FileHash {
            relative_path: "missing-out.txt".into(),
            expected_sha256: sha256_hex(b"x"),
            expected_content: None,
        }],
    });
    assert_eq!(result.status, VerificationStatus::Failed);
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
    fs::write(root.join("workspace").join("m.txt"), "içerik").unwrap();
    let mut engine = VerificationEngine::open(&root).unwrap();
    let mut claimed = engine.collect_file("task-1", "m.txt").unwrap();
    claimed.source = "model".into();
    claimed.collector_id = "file-evidence-collector".into();
    assert!(engine.ingest_evidence(claimed).is_err());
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
    engine.collect_file("task-1", "c.txt").unwrap();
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
    assert_eq!(result.status, VerificationStatus::Failed);
    assert!(!result.verified_success);
}

#[test]
fn empty_evidence_cannot_verify() {
    let root = temp_root("empty");
    fs::write(root.join("workspace").join("empty.txt"), "").unwrap();
    let mut engine = VerificationEngine::open(&root).unwrap();
    assert!(engine.collect_file("task-1", "empty.txt").is_err());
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
fn external_caller_cannot_impersonate_stored_command_collector() {
    let root = temp_root("impersonate-cmd");
    let mut engine = VerificationEngine::open(&root).unwrap();
    let collector = CommandEvidenceCollector;
    let forged = collector.ingest_stored(
        "task-cmd",
        "stored-command-output",
        r#"{"exit_code":0,"stdout":"ok","stderr":""}"#,
    );
    assert!(
        forged.is_err(),
        "dış çağıran stored-command-evidence kimliğiyle kanıt üretememelidir"
    );
    if let Ok(evidence) = forged {
        assert!(engine.ingest_evidence(evidence).is_err());
    }
    let listed = engine.list_task_evidence("task-cmd").unwrap();
    assert!(listed.is_empty());
}

#[test]
fn external_forged_file_evidence_is_not_accepted_as_collector_output() {
    let root = temp_root("forged-file");
    fs::write(root.join("workspace").join("real.txt"), "gerçek").unwrap();
    let mut engine = VerificationEngine::open(&root).unwrap();
    let collector = FileEvidenceCollector::new(root.join("workspace"));
    let mut forged = collector.collect("task-1", "real.txt").unwrap();
    forged.content = Some("sahte içerik".into());
    forged.content_hash = sha256_hex("sahte içerik".as_bytes());
    forged.collector_id = "file-evidence-collector".into();
    assert!(
        engine.ingest_evidence(forged).is_err(),
        "dışarıdan üretilen dosya kanıtı collector çıktısı sayılamaz"
    );
    let collected = collector.collect("task-1", "real.txt").unwrap();
    assert_eq!(collected.collector_id, "file-evidence-collector");
    engine.ingest_evidence(collected).unwrap();
}

#[test]
fn fake_provenance_cannot_produce_verified() {
    let root = temp_root("fake-prov");
    let mut engine = VerificationEngine::open(&root).unwrap();
    let collector = CommandEvidenceCollector;
    if let Ok(evidence) = collector.ingest_stored(
        "task-cmd",
        "attacker",
        r#"{"exit_code":0,"stdout":"ok","stderr":""}"#,
    ) {
        let _ = engine.ingest_evidence(evidence);
    }
    let collector_file = FileEvidenceCollector::new(root.join("workspace"));
    if let Ok(mut forged_file) = collector_file.collect("task-cmd", "missing.txt") {
        forged_file.collector_id = "file-evidence-collector".into();
        let _ = engine.ingest_evidence(forged_file);
    }
    let command_result = engine.verify(&VerificationRequest {
        task_id: "task-cmd".into(),
        expected_result: "komut".into(),
        actual_result: "başarılı".into(),
        evidence_ids: vec![],
        rules: vec![VerificationRule::CommandOutput {
            expected_exit_code: 0,
            stdout_contains: Some("ok".into()),
        }],
    });
    assert_eq!(command_result.status, VerificationStatus::NotImplemented);
    assert!(!command_result.verified_success);

    let file_result = engine.verify(&VerificationRequest {
        task_id: "task-cmd".into(),
        expected_result: "dosya".into(),
        actual_result: "başarılı".into(),
        evidence_ids: vec![],
        rules: vec![VerificationRule::FileHash {
            relative_path: "missing.txt".into(),
            expected_sha256: sha256_hex(b"sahte"),
            expected_content: None,
        }],
    });
    assert_eq!(file_result.status, VerificationStatus::Failed);
    assert!(!file_result.verified_success);
}

#[test]
fn real_file_collector_evidence_still_verifies() {
    let root = temp_root("real-file");
    fs::write(root.join("workspace").join("ok.txt"), "doğrulansın").unwrap();
    let mut engine = VerificationEngine::open(&root).unwrap();
    let evidence = engine.collect_file("task-1", "ok.txt").unwrap();
    let result = engine.verify(&VerificationRequest {
        task_id: "task-1".into(),
        expected_result: "dosya".into(),
        actual_result: "yazıldı".into(),
        evidence_ids: vec![evidence.evidence_id],
        rules: vec![VerificationRule::FileHash {
            relative_path: "ok.txt".into(),
            expected_sha256: sha256_hex("doğrulansın".as_bytes()),
            expected_content: Some("doğrulansın".into()),
        }],
    });
    assert_eq!(result.status, VerificationStatus::Verified);
    assert!(result.verified_success);
}

#[test]
fn sqlite_command_provenance_tamper_cannot_verify() {
    let root = temp_root("sql-cmd-prov");
    {
        let _engine = VerificationEngine::open(&root).unwrap();
    }
    let payload = r#"{"exit_code":0,"stdout":"ok","stderr":""}"#;
    let conn = open_evidence_db(&root);
    conn.execute(
        "INSERT INTO evidence (
            evidence_id, task_id, evidence_type, source, collected_at, content, content_ref,
            content_hash, metadata_json, collector_id, integrity_status, provenance
        ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
        params![
            "ev-forged-cmd",
            "task-cmd",
            "command_output",
            "stored-command-output",
            "2026-12-31T00:00:00.000Z",
            payload,
            Option::<String>::None,
            sha256_hex(payload.as_bytes()),
            "{}",
            "stored-command-evidence",
            "intact",
            "stored-command-collector"
        ],
    )
    .unwrap();
    drop(conn);

    let mut engine = VerificationEngine::open(&root).unwrap();
    let result = engine.verify(&VerificationRequest {
        task_id: "task-cmd".into(),
        expected_result: "komut".into(),
        actual_result: "başarılı".into(),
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
fn sqlite_file_provenance_tamper_requires_file_revalidation() {
    let root = temp_root("sql-file-prov");
    fs::write(root.join("workspace").join("real.txt"), "gerçek içerik").unwrap();
    let evidence_id = {
        let mut engine = VerificationEngine::open(&root).unwrap();
        engine
            .collect_file("task-1", "real.txt")
            .unwrap()
            .evidence_id
    };
    let conn = open_evidence_db(&root);
    conn.execute(
        "UPDATE evidence SET provenance = 'untrusted', content = 'sahte', content_hash = ?1 WHERE evidence_id = ?2",
        params![sha256_hex(b"sahte"), evidence_id],
    )
    .unwrap();
    conn.execute(
        "UPDATE evidence SET provenance = 'file-collector' WHERE evidence_id = ?1",
        params![evidence_id],
    )
    .unwrap();
    drop(conn);

    let mut engine = VerificationEngine::open(&root).unwrap();
    assert!(
        engine.get_evidence(&evidence_id).is_err(),
        "dosya yeniden doğrulanmadan saklanan kayıt güvenilir sayılamaz"
    );
    let result = engine.verify(&VerificationRequest {
        task_id: "task-1".into(),
        expected_result: "dosya".into(),
        actual_result: "tamam".into(),
        evidence_ids: vec![evidence_id],
        rules: vec![VerificationRule::FileHash {
            relative_path: "real.txt".into(),
            expected_sha256: sha256_hex(b"sahte"),
            expected_content: Some("sahte".into()),
        }],
    });
    assert_eq!(result.status, VerificationStatus::Failed);
    assert!(!result.verified_success);
}

#[test]
fn sqlite_hash_and_provenance_tamper_cannot_forge_evidence() {
    let root = temp_root("sql-hash-prov");
    {
        let _engine = VerificationEngine::open(&root).unwrap();
    }
    let fake = "sahte-dosya";
    let conn = open_evidence_db(&root);
    conn.execute(
        "INSERT INTO evidence (
            evidence_id, task_id, evidence_type, source, collected_at, content, content_ref,
            content_hash, metadata_json, collector_id, integrity_status, provenance
        ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
        params![
            "ev-forged-file",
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

    let mut engine = VerificationEngine::open(&root).unwrap();
    assert!(engine.get_evidence("ev-forged-file").is_err());
    let result = engine.verify(&VerificationRequest {
        task_id: "task-1".into(),
        expected_result: "dosya".into(),
        actual_result: "tamam".into(),
        evidence_ids: vec!["ev-forged-file".into()],
        rules: vec![VerificationRule::FileHash {
            relative_path: "ghost.txt".into(),
            expected_sha256: sha256_hex(fake.as_bytes()),
            expected_content: Some(fake.into()),
        }],
    });
    assert_eq!(result.status, VerificationStatus::Failed);
    assert!(!result.verified_success);
}

#[test]
fn real_file_evidence_reverifies_after_restart() {
    let root = temp_root("sql-restart");
    fs::write(root.join("workspace").join("keep.txt"), "kalıcı doğru").unwrap();
    let evidence_id = {
        let mut engine = VerificationEngine::open(&root).unwrap();
        engine
            .collect_file("task-keep", "keep.txt")
            .unwrap()
            .evidence_id
    };
    let mut engine = VerificationEngine::open(&root).unwrap();
    let loaded = engine.get_evidence(&evidence_id).unwrap();
    assert_eq!(loaded.content.as_deref(), Some("kalıcı doğru"));
    let result = engine.verify(&VerificationRequest {
        task_id: "task-keep".into(),
        expected_result: "dosya".into(),
        actual_result: "yazıldı".into(),
        evidence_ids: vec![evidence_id],
        rules: vec![VerificationRule::FileHash {
            relative_path: "keep.txt".into(),
            expected_sha256: sha256_hex("kalıcı doğru".as_bytes()),
            expected_content: Some("kalıcı doğru".into()),
        }],
    });
    assert_eq!(result.status, VerificationStatus::Verified);
    assert!(result.verified_success);
}

#[test]
fn legacy_migration_rows_are_not_trusted() {
    let root = temp_root("sql-legacy");
    let index = root.join("evidence").join("index");
    fs::create_dir_all(&index).unwrap();
    let db = index.join("maraton_evidence.sqlite3");
    {
        let conn = Connection::open(&db).unwrap();
        conn.execute_batch(
            "CREATE TABLE schema_migrations (version INTEGER PRIMARY KEY, applied_at TEXT NOT NULL);
             INSERT INTO schema_migrations(version, applied_at) VALUES (1, '2026-01-01T00:00:00.000Z');
             CREATE TABLE evidence (
                evidence_id TEXT PRIMARY KEY,
                task_id TEXT NOT NULL,
                evidence_type TEXT NOT NULL,
                source TEXT NOT NULL,
                collected_at TEXT NOT NULL,
                content TEXT,
                content_ref TEXT,
                content_hash TEXT NOT NULL,
                metadata_json TEXT NOT NULL,
                collector_id TEXT NOT NULL,
                integrity_status TEXT NOT NULL
             );
             CREATE TABLE verification_audit (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                timestamp TEXT NOT NULL,
                task_id TEXT NOT NULL,
                event TEXT NOT NULL,
                detail TEXT NOT NULL
             );",
        )
        .unwrap();
        let payload = r#"{"exit_code":0,"stdout":"ok","stderr":""}"#;
        conn.execute(
            "INSERT INTO evidence (
                evidence_id, task_id, evidence_type, source, collected_at, content, content_ref,
                content_hash, metadata_json, collector_id, integrity_status
            ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
            params![
                "ev-legacy-cmd",
                "task-legacy",
                "command_output",
                "stored-command-output",
                "2026-01-01T00:00:00.000Z",
                payload,
                Option::<String>::None,
                sha256_hex(payload.as_bytes()),
                "{}",
                "stored-command-evidence",
                "intact"
            ],
        )
        .unwrap();
    }

    let mut engine = VerificationEngine::open(&root).unwrap();
    let result = engine.verify(&VerificationRequest {
        task_id: "task-legacy".into(),
        expected_result: "komut".into(),
        actual_result: "başarılı".into(),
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
fn persisted_command_evidence_with_command_rule_is_not_implemented() {
    let root = temp_root("persist-cmd");
    {
        let _engine = VerificationEngine::open(&root).unwrap();
    }
    let payload = r#"{"exit_code":0,"stdout":"ok","stderr":""}"#;
    let conn = open_evidence_db(&root);
    conn.execute(
        "INSERT INTO evidence (
            evidence_id, task_id, evidence_type, source, collected_at, content, content_ref,
            content_hash, metadata_json, collector_id, integrity_status, provenance
        ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
        params![
            "ev-persist-cmd",
            "task-cmd",
            "command_output",
            "stored-command-output",
            "2026-12-31T00:00:00.000Z",
            payload,
            Option::<String>::None,
            sha256_hex(payload.as_bytes()),
            "{}",
            "stored-command-evidence",
            "intact",
            "untrusted"
        ],
    )
    .unwrap();
    drop(conn);

    let mut engine = VerificationEngine::open(&root).unwrap();
    let result = engine.verify(&VerificationRequest {
        task_id: "task-cmd".into(),
        expected_result: "komut".into(),
        actual_result: "başarılı".into(),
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
fn sqlite_command_hash_and_provenance_tamper_is_not_verified() {
    let root = temp_root("sql-cmd-hash");
    {
        let _engine = VerificationEngine::open(&root).unwrap();
    }
    let payload = r#"{"exit_code":0,"stdout":"forged","stderr":""}"#;
    let conn = open_evidence_db(&root);
    conn.execute(
        "INSERT INTO evidence (
            evidence_id, task_id, evidence_type, source, collected_at, content, content_ref,
            content_hash, metadata_json, collector_id, integrity_status, provenance
        ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
        params![
            "ev-tamper-cmd",
            "task-cmd",
            "command_output",
            "stored-command-output",
            "2026-12-31T00:00:00.000Z",
            payload,
            Option::<String>::None,
            sha256_hex(payload.as_bytes()),
            "{}",
            "stored-command-evidence",
            "intact",
            "stored-command-collector"
        ],
    )
    .unwrap();
    drop(conn);

    let mut engine = VerificationEngine::open(&root).unwrap();
    let result = engine.verify(&VerificationRequest {
        task_id: "task-cmd".into(),
        expected_result: "komut".into(),
        actual_result: "başarılı".into(),
        evidence_ids: vec![],
        rules: vec![VerificationRule::CommandOutput {
            expected_exit_code: 0,
            stdout_contains: Some("forged".into()),
        }],
    });
    assert_eq!(result.status, VerificationStatus::NotImplemented);
    assert!(!result.verified_success);
}

#[test]
fn sqlite_command_hash_mismatch_fails_integrity() {
    let root = temp_root("sql-cmd-mismatch");
    {
        let _engine = VerificationEngine::open(&root).unwrap();
    }
    let payload = r#"{"exit_code":0,"stdout":"ok","stderr":""}"#;
    let conn = open_evidence_db(&root);
    conn.execute(
        "INSERT INTO evidence (
            evidence_id, task_id, evidence_type, source, collected_at, content, content_ref,
            content_hash, metadata_json, collector_id, integrity_status, provenance
        ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
        params![
            "ev-mismatch-cmd",
            "task-cmd",
            "command_output",
            "stored-command-output",
            "2026-12-31T00:00:00.000Z",
            payload,
            Option::<String>::None,
            sha256_hex(b"baska-hash"),
            "{}",
            "stored-command-evidence",
            "intact",
            "stored-command-collector"
        ],
    )
    .unwrap();
    drop(conn);

    let mut engine = VerificationEngine::open(&root).unwrap();
    let result = engine.verify(&VerificationRequest {
        task_id: "task-cmd".into(),
        expected_result: "komut".into(),
        actual_result: "başarılı".into(),
        evidence_ids: vec![],
        rules: vec![VerificationRule::CommandOutput {
            expected_exit_code: 0,
            stdout_contains: Some("ok".into()),
        }],
    });
    assert_eq!(result.status, VerificationStatus::Failed);
    assert!(!result.verified_success);
}

#[test]
fn external_command_output_is_rejected() {
    let collector = CommandEvidenceCollector;
    let result = collector.ingest_stored(
        "task-cmd",
        "attacker",
        r#"{"exit_code":0,"stdout":"ok","stderr":""}"#,
    );
    assert!(result.is_err());
}

#[test]
fn missing_command_evidence_is_not_implemented() {
    let root = temp_root("cmd-missing-exact");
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
