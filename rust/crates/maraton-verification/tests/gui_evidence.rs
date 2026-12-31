use maraton_verification::{
    sha256_hex, FakeGuiObserver, GuiObservation, VerificationEngine, VerificationRequest,
    VerificationRule, VerificationStatus,
};
use rusqlite::{params, Connection};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

const TINY_PNG: &[u8] = &[
    0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x48, 0x44, 0x52,
    0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1F, 0x15, 0xC4,
    0x89, 0x00, 0x00, 0x00, 0x0A, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9C, 0x63, 0x00, 0x01, 0x00, 0x00,
    0x05, 0x00, 0x01, 0x0D, 0x0A, 0x2D, 0xB4, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45, 0x4E, 0x44, 0xAE,
    0x42, 0x60, 0x82,
];

fn temp_root(name: &str) -> PathBuf {
    let root = std::env::temp_dir().join(format!(
        "maraton-gui-ev-{name}-{}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    fs::create_dir_all(root.join("workspace")).unwrap();
    root
}

fn observation(window: &str) -> GuiObservation {
    GuiObservation {
        session_id_hash: sha256_hex(b"test-session"),
        collected_at: maraton_verification::now_rfc3339(),
        focused_window: window.into(),
        windows: vec![window.into(), "Other".into()],
        ui_elements: vec!["button:Save".into()],
        screenshot_png: TINY_PNG.to_vec(),
        observation_ok: true,
        failure_reason: None,
    }
}

fn engine_with(root: &Path, observer: FakeGuiObserver) -> VerificationEngine {
    VerificationEngine::open_with_gui_observer(root, Arc::new(observer)).unwrap()
}

fn evidence_db(root: &Path) -> PathBuf {
    root.join("evidence")
        .join("index")
        .join("maraton_evidence.sqlite3")
}

#[test]
fn matching_gui_window_is_verified() {
    let root = temp_root("match");
    let mut engine = engine_with(
        &root,
        FakeGuiObserver::ready(observation("Maraton Settings")),
    );
    let evidence = engine.collect_gui("task-gui").unwrap();
    assert_eq!(evidence.collector_id, "gui-evidence-collector");
    assert_eq!(evidence.task_id, "task-gui");
    assert_eq!(evidence.evidence_type.as_str(), "gui_state");
    assert!(!evidence.content_hash.is_empty());
    assert!(evidence.metadata.get("session_id_hash").is_some());
    assert!(evidence.metadata.get("screenshot_hash").is_some());
    let result = engine.verify(&VerificationRequest {
        task_id: "task-gui".into(),
        expected_result: "pencere açık".into(),
        actual_result: "model tamam dedi".into(),
        evidence_ids: vec![evidence.evidence_id],
        rules: vec![VerificationRule::GuiState {
            expected_window: "Maraton Settings".into(),
        }],
    });
    assert_eq!(result.status, VerificationStatus::Verified);
    assert!(result.verified_success);
}

#[test]
fn wrong_gui_window_fails() {
    let root = temp_root("wrong");
    let mut engine = engine_with(&root, FakeGuiObserver::ready(observation("Other App")));
    let evidence = engine.collect_gui("task-gui").unwrap();
    let result = engine.verify(&VerificationRequest {
        task_id: "task-gui".into(),
        expected_result: "pencere".into(),
        actual_result: "açıldı".into(),
        evidence_ids: vec![evidence.evidence_id],
        rules: vec![VerificationRule::GuiState {
            expected_window: "Maraton Settings".into(),
        }],
    });
    assert_eq!(result.status, VerificationStatus::Failed);
    assert!(!result.verified_success);
}

#[test]
fn gui_rule_without_evidence_is_not_verified() {
    let root = temp_root("missing");
    let mut engine = engine_with(&root, FakeGuiObserver::ready(observation("Maraton")));
    let result = engine.verify(&VerificationRequest {
        task_id: "task-gui".into(),
        expected_result: "pencere".into(),
        actual_result: "model tamam".into(),
        evidence_ids: vec![],
        rules: vec![VerificationRule::GuiState {
            expected_window: "Maraton".into(),
        }],
    });
    assert_ne!(result.status, VerificationStatus::Verified);
    assert!(!result.verified_success);
}

#[test]
fn observer_failure_is_fail_closed() {
    let root = temp_root("fail");
    let mut engine = engine_with(&root, FakeGuiObserver::unavailable("ekran yok"));
    let collect = engine.collect_gui("task-gui");
    assert!(collect.is_err());
    let result = engine.verify(&VerificationRequest {
        task_id: "task-gui".into(),
        expected_result: "pencere".into(),
        actual_result: "açıldı".into(),
        evidence_ids: vec![],
        rules: vec![VerificationRule::GuiState {
            expected_window: "Maraton".into(),
        }],
    });
    assert_ne!(result.status, VerificationStatus::Verified);
    assert!(!result.verified_success);
}

#[test]
fn fake_model_gui_evidence_is_rejected() {
    let root = temp_root("fake");
    let mut engine = engine_with(&root, FakeGuiObserver::ready(observation("Maraton")));
    let mut claimed = engine.collect_gui("task-gui").unwrap();
    claimed.source = "model".into();
    claimed.collector_id = "model-self-report".into();
    assert!(engine.ingest_evidence(claimed).is_err());
}

#[test]
fn gui_evidence_from_another_task_is_rejected() {
    let root = temp_root("task");
    let mut engine = engine_with(&root, FakeGuiObserver::ready(observation("Maraton")));
    let evidence = engine.collect_gui("task-a").unwrap();
    let listed = engine.verify(&VerificationRequest {
        task_id: "task-b".into(),
        expected_result: "pencere".into(),
        actual_result: "açıldı".into(),
        evidence_ids: vec![evidence.evidence_id.clone()],
        rules: vec![VerificationRule::GuiState {
            expected_window: "Maraton".into(),
        }],
    });
    assert_ne!(listed.status, VerificationStatus::Verified);
    assert!(!listed.verified_success);

    let con = Connection::open(evidence_db(&root)).unwrap();
    con.execute(
        "UPDATE evidence SET task_id = ?1 WHERE evidence_id = ?2",
        params!["task-b", evidence.evidence_id],
    )
    .unwrap();
    drop(con);
    let mut engine = engine_with(&root, FakeGuiObserver::ready(observation("Maraton")));
    let rewritten = engine.verify(&VerificationRequest {
        task_id: "task-b".into(),
        expected_result: "pencere".into(),
        actual_result: "açıldı".into(),
        evidence_ids: vec![],
        rules: vec![VerificationRule::GuiState {
            expected_window: "Maraton".into(),
        }],
    });
    assert_eq!(rewritten.status, VerificationStatus::Failed);
    assert!(!rewritten.verified_success);
}

#[test]
fn tampered_gui_hash_cannot_verify() {
    let root = temp_root("tamper");
    let mut engine = engine_with(&root, FakeGuiObserver::ready(observation("Maraton")));
    let evidence = engine.collect_gui("task-gui").unwrap();
    let con = Connection::open(evidence_db(&root)).unwrap();
    con.execute(
        "UPDATE evidence SET content_hash = ?1 WHERE evidence_id = ?2",
        params![sha256_hex(b"forged"), evidence.evidence_id],
    )
    .unwrap();
    drop(con);
    let mut engine = engine_with(&root, FakeGuiObserver::ready(observation("Maraton")));
    let result = engine.verify(&VerificationRequest {
        task_id: "task-gui".into(),
        expected_result: "pencere".into(),
        actual_result: "açıldı".into(),
        evidence_ids: vec![evidence.evidence_id],
        rules: vec![VerificationRule::GuiState {
            expected_window: "Maraton".into(),
        }],
    });
    assert_eq!(result.status, VerificationStatus::Failed);
    assert!(!result.verified_success);
}

#[test]
fn stale_gui_evidence_cannot_verify() {
    let root = temp_root("stale");
    let mut stale = observation("Maraton");
    stale.collected_at = "2020-01-01T00:00:00.000Z".into();
    let mut engine = engine_with(&root, FakeGuiObserver::ready(stale));
    assert!(engine.collect_gui("task-gui").is_err());
    let result = engine.verify(&VerificationRequest {
        task_id: "task-gui".into(),
        expected_result: "pencere".into(),
        actual_result: "açıldı".into(),
        evidence_ids: vec![],
        rules: vec![VerificationRule::GuiState {
            expected_window: "Maraton".into(),
        }],
    });
    assert_ne!(result.status, VerificationStatus::Verified);
    assert!(!result.verified_success);
}

#[test]
fn missing_screenshot_is_fail_closed() {
    let root = temp_root("noshot");
    let mut broken = observation("Maraton");
    broken.screenshot_png.clear();
    let mut engine = engine_with(&root, FakeGuiObserver::ready(broken));
    assert!(engine.collect_gui("task-gui").is_err());
}

#[test]
fn ingest_stored_gui_json_is_rejected() {
    let collector = maraton_verification::GuiEvidenceCollector;
    assert!(collector
        .ingest_stored("task-gui", "external", "{\"window\":\"Maraton\"}")
        .is_err());
}

#[test]
fn live_gui_collection_without_session_never_verifies() {
    if maraton_verification::gui_session_available() {
        return;
    }
    let root = temp_root("nosession");
    let mut engine = VerificationEngine::open(&root).unwrap();
    assert!(engine.collect_gui("task-gui").is_err());
    let result = engine.verify(&VerificationRequest {
        task_id: "task-gui".into(),
        expected_result: "pencere".into(),
        actual_result: "açıldı".into(),
        evidence_ids: vec![],
        rules: vec![VerificationRule::GuiState {
            expected_window: "Maraton".into(),
        }],
    });
    assert_ne!(result.status, VerificationStatus::Verified);
    assert!(!result.verified_success);
}

#[test]
fn screenshot_symlink_and_path_escape_are_rejected() {
    let root = temp_root("symlink");
    let mut engine = engine_with(&root, FakeGuiObserver::ready(observation("Maraton")));
    let evidence = engine.collect_gui("task-gui").unwrap();
    let screenshot = root.join(evidence.content_ref.clone().unwrap());
    let outside = root.join("outside.png");
    fs::write(&outside, TINY_PNG).unwrap();
    fs::remove_file(&screenshot).unwrap();
    std::os::unix::fs::symlink(&outside, &screenshot).unwrap();
    let result = engine.verify(&VerificationRequest {
        task_id: "task-gui".into(),
        expected_result: "pencere".into(),
        actual_result: "açıldı".into(),
        evidence_ids: vec![evidence.evidence_id],
        rules: vec![VerificationRule::GuiState {
            expected_window: "Maraton".into(),
        }],
    });
    assert_eq!(result.status, VerificationStatus::Failed);
    assert!(!result.verified_success);
}

#[test]
fn tampered_screenshot_bytes_cannot_verify() {
    let root = temp_root("shot-tamper");
    let mut engine = engine_with(&root, FakeGuiObserver::ready(observation("Maraton")));
    let evidence = engine.collect_gui("task-gui").unwrap();
    let screenshot = root.join(evidence.content_ref.clone().unwrap());
    fs::write(&screenshot, b"\x89PNG\r\n\x1a\nforged").unwrap();
    let result = engine.verify(&VerificationRequest {
        task_id: "task-gui".into(),
        expected_result: "pencere".into(),
        actual_result: "açıldı".into(),
        evidence_ids: vec![evidence.evidence_id],
        rules: vec![VerificationRule::GuiState {
            expected_window: "Maraton".into(),
        }],
    });
    assert_eq!(result.status, VerificationStatus::Failed);
    assert!(!result.verified_success);
}

#[test]
fn tampered_receipt_or_timestamp_cannot_verify() {
    let root = temp_root("receipt");
    let mut engine = engine_with(&root, FakeGuiObserver::ready(observation("Maraton")));
    let evidence = engine.collect_gui("task-gui").unwrap();
    let con = Connection::open(evidence_db(&root)).unwrap();
    con.execute(
        "UPDATE gui_observation_receipt SET payload_sha256 = ?1",
        params![sha256_hex(b"forged-receipt")],
    )
    .unwrap();
    drop(con);
    let mut engine = engine_with(&root, FakeGuiObserver::ready(observation("Maraton")));
    let receipt = engine.verify(&VerificationRequest {
        task_id: "task-gui".into(),
        expected_result: "pencere".into(),
        actual_result: "açıldı".into(),
        evidence_ids: vec![evidence.evidence_id.clone()],
        rules: vec![VerificationRule::GuiState {
            expected_window: "Maraton".into(),
        }],
    });
    assert_eq!(receipt.status, VerificationStatus::Failed);

    let root = temp_root("time");
    let mut engine = engine_with(&root, FakeGuiObserver::ready(observation("Maraton")));
    let evidence = engine.collect_gui("task-gui").unwrap();
    let con = Connection::open(evidence_db(&root)).unwrap();
    con.execute(
        "UPDATE evidence SET collected_at = ?1 WHERE evidence_id = ?2",
        params!["2099-01-01T00:00:00.000Z", evidence.evidence_id],
    )
    .unwrap();
    drop(con);
    let mut engine = engine_with(&root, FakeGuiObserver::ready(observation("Maraton")));
    let future = engine.verify(&VerificationRequest {
        task_id: "task-gui".into(),
        expected_result: "pencere".into(),
        actual_result: "açıldı".into(),
        evidence_ids: vec![],
        rules: vec![VerificationRule::GuiState {
            expected_window: "Maraton".into(),
        }],
    });
    assert_ne!(future.status, VerificationStatus::Verified);
    assert!(!future.verified_success);
}

#[test]
fn session_change_rejects_previous_gui_evidence() {
    let root = temp_root("session");
    let mut engine = engine_with(&root, FakeGuiObserver::ready(observation("Maraton")));
    let evidence = engine.collect_gui("task-gui").unwrap();
    let mut engine = VerificationEngine::open_with_gui_observer(
        &root,
        Arc::new(
            FakeGuiObserver::ready(observation("Maraton"))
                .with_session(sha256_hex(b"other-session")),
        ),
    )
    .unwrap();
    let result = engine.verify(&VerificationRequest {
        task_id: "task-gui".into(),
        expected_result: "pencere".into(),
        actual_result: "açıldı".into(),
        evidence_ids: vec![evidence.evidence_id],
        rules: vec![VerificationRule::GuiState {
            expected_window: "Maraton".into(),
        }],
    });
    assert_eq!(result.status, VerificationStatus::Failed);
    assert!(!result.verified_success);
}

#[test]
fn future_gui_timestamp_is_rejected_at_collect() {
    let root = temp_root("future");
    let mut future = observation("Maraton");
    future.collected_at = "2099-01-01T00:00:00.000Z".into();
    let mut engine = engine_with(&root, FakeGuiObserver::ready(future));
    assert!(engine.collect_gui("task-gui").is_err());
}

#[test]
fn helper_create_failure_leaves_no_orphan_receipt_or_evidence() {
    use std::os::unix::fs::PermissionsExt;
    let root = temp_root("helper-write-fail");
    let gui_dir = root.join("evidence").join("gui");
    fs::create_dir_all(&gui_dir).unwrap();
    if maraton_verification::gui_session_available() {
        let mut permissions = fs::metadata(&gui_dir).unwrap().permissions();
        permissions.set_mode(0o555);
        fs::set_permissions(&gui_dir, permissions).unwrap();
    }
    let mut engine = VerificationEngine::open(&root).unwrap();
    assert!(engine.collect_gui("task-gui").is_err());
    if gui_dir.exists() {
        let mut restore = fs::metadata(&gui_dir).unwrap().permissions();
        restore.set_mode(0o700);
        let _ = fs::set_permissions(&gui_dir, restore);
        let leftovers: Vec<_> = fs::read_dir(&gui_dir)
            .unwrap()
            .filter_map(|entry| entry.ok())
            .map(|entry| entry.path())
            .filter(|path| {
                path.file_name()
                    .and_then(|name| name.to_str())
                    .is_some_and(|name| {
                        name.starts_with("observe_helper") || name.ends_with(".png")
                    })
            })
            .collect();
        assert!(
            leftovers.is_empty(),
            "helper veya screenshot artığı kaldı: {leftovers:?}"
        );
    }
    let con = Connection::open(evidence_db(&root)).unwrap();
    let receipts: i64 = con
        .query_row("SELECT COUNT(*) FROM gui_observation_receipt", [], |row| {
            row.get(0)
        })
        .unwrap();
    let evidence: i64 = con
        .query_row("SELECT COUNT(*) FROM evidence", [], |row| row.get(0))
        .unwrap();
    assert_eq!(receipts, 0);
    assert_eq!(evidence, 0);
}

#[test]
fn screenshot_write_failure_leaves_no_orphan_receipt_or_evidence() {
    use std::os::unix::fs::PermissionsExt;
    let root = temp_root("shot-write-fail");
    let gui_dir = root.join("evidence").join("gui");
    fs::create_dir_all(&gui_dir).unwrap();
    let mut permissions = fs::metadata(&gui_dir).unwrap().permissions();
    permissions.set_mode(0o555);
    fs::set_permissions(&gui_dir, permissions).unwrap();
    let mut engine = engine_with(&root, FakeGuiObserver::ready(observation("Maraton")));
    assert!(engine.collect_gui("task-gui").is_err());
    let mut restore = fs::metadata(&gui_dir).unwrap().permissions();
    restore.set_mode(0o700);
    fs::set_permissions(&gui_dir, restore).unwrap();
    let leftovers: Vec<_> = fs::read_dir(&gui_dir)
        .unwrap()
        .filter_map(|entry| entry.ok())
        .map(|entry| entry.path())
        .filter(|path| path.extension().and_then(|ext| ext.to_str()) == Some("png"))
        .collect();
    assert!(
        leftovers.is_empty(),
        "yazılamayan screenshot artığı kaldı: {leftovers:?}"
    );
    let con = Connection::open(evidence_db(&root)).unwrap();
    let receipts: i64 = con
        .query_row("SELECT COUNT(*) FROM gui_observation_receipt", [], |row| {
            row.get(0)
        })
        .unwrap();
    let evidence: i64 = con
        .query_row("SELECT COUNT(*) FROM evidence", [], |row| row.get(0))
        .unwrap();
    assert_eq!(receipts, 0);
    assert_eq!(evidence, 0);
    let result = engine.verify(&VerificationRequest {
        task_id: "task-gui".into(),
        expected_result: "pencere".into(),
        actual_result: "açıldı".into(),
        evidence_ids: vec![],
        rules: vec![VerificationRule::GuiState {
            expected_window: "Maraton".into(),
        }],
    });
    assert_ne!(result.status, VerificationStatus::Verified);
    assert!(!result.verified_success);
}

#[test]
fn matching_gui_screenshot_is_created_with_bound_hash() {
    let root = temp_root("shot-ok");
    let mut engine = engine_with(
        &root,
        FakeGuiObserver::ready(observation("Maraton Settings")),
    );
    let evidence = engine.collect_gui("task-gui").unwrap();
    let screenshot = root.join(evidence.content_ref.clone().unwrap());
    let bytes = fs::read(&screenshot).unwrap();
    assert_eq!(bytes, TINY_PNG);
    assert_eq!(
        evidence
            .metadata
            .get("screenshot_hash")
            .and_then(|value| value.as_str())
            .unwrap(),
        sha256_hex(&bytes)
    );
    let result = engine.verify(&VerificationRequest {
        task_id: "task-gui".into(),
        expected_result: "pencere açık".into(),
        actual_result: "model tamam dedi".into(),
        evidence_ids: vec![evidence.evidence_id],
        rules: vec![VerificationRule::GuiState {
            expected_window: "Maraton Settings".into(),
        }],
    });
    assert_eq!(result.status, VerificationStatus::Verified);
    assert!(result.verified_success);
}

#[test]
fn failed_gui_collect_leaves_no_orphan_receipt_or_screenshot() {
    let root = temp_root("orphan");
    let mut broken = observation("Maraton");
    broken.screenshot_png.clear();
    let mut engine = engine_with(&root, FakeGuiObserver::ready(broken));
    assert!(engine.collect_gui("task-gui").is_err());
    let gui_dir = root.join("evidence").join("gui");
    if gui_dir.exists() {
        let leftovers: Vec<_> = fs::read_dir(&gui_dir)
            .unwrap()
            .filter_map(|entry| entry.ok())
            .map(|entry| entry.path())
            .filter(|path| path.extension().and_then(|ext| ext.to_str()) == Some("png"))
            .collect();
        assert!(
            leftovers.is_empty(),
            "yarım screenshot kaldı: {leftovers:?}"
        );
    }
    let con = Connection::open(evidence_db(&root)).unwrap();
    let receipts: i64 = con
        .query_row("SELECT COUNT(*) FROM gui_observation_receipt", [], |row| {
            row.get(0)
        })
        .unwrap();
    let evidence: i64 = con
        .query_row("SELECT COUNT(*) FROM evidence", [], |row| row.get(0))
        .unwrap();
    assert_eq!(receipts, 0);
    assert_eq!(evidence, 0);
}

#[test]
fn missing_gui_receipt_cannot_verify() {
    let root = temp_root("noreceipt");
    let mut engine = engine_with(&root, FakeGuiObserver::ready(observation("Maraton")));
    let evidence = engine.collect_gui("task-gui").unwrap();
    let con = Connection::open(evidence_db(&root)).unwrap();
    con.execute("DELETE FROM gui_observation_receipt", [])
        .unwrap();
    drop(con);
    let mut engine = engine_with(&root, FakeGuiObserver::ready(observation("Maraton")));
    let result = engine.verify(&VerificationRequest {
        task_id: "task-gui".into(),
        expected_result: "pencere".into(),
        actual_result: "açıldı".into(),
        evidence_ids: vec![evidence.evidence_id],
        rules: vec![VerificationRule::GuiState {
            expected_window: "Maraton".into(),
        }],
    });
    assert_eq!(result.status, VerificationStatus::Failed);
    assert!(!result.verified_success);
}

#[test]
fn duplicate_gui_receipt_id_is_rejected() {
    let root = temp_root("dup-receipt");
    let mut engine = engine_with(&root, FakeGuiObserver::ready(observation("Maraton")));
    let evidence = engine.collect_gui("task-gui").unwrap();
    let observation_id = evidence
        .metadata
        .get("observation_id")
        .and_then(|value| value.as_str())
        .unwrap()
        .to_string();
    let con = Connection::open(evidence_db(&root)).unwrap();
    let duplicate = con.execute(
        "INSERT INTO gui_observation_receipt (
            observation_id, task_id, payload_sha256, screenshot_sha256, session_id_hash, collected_at
        ) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        params![
            observation_id,
            "task-gui",
            sha256_hex(b"dup"),
            sha256_hex(b"dup-shot"),
            sha256_hex(b"test-session"),
            maraton_verification::now_rfc3339()
        ],
    );
    assert!(duplicate.is_err());
}

#[test]
fn gui_receipt_from_another_task_cannot_verify() {
    let root = temp_root("receipt-task");
    let mut engine = engine_with(&root, FakeGuiObserver::ready(observation("Maraton")));
    let evidence = engine.collect_gui("task-a").unwrap();
    let con = Connection::open(evidence_db(&root)).unwrap();
    con.execute(
        "UPDATE gui_observation_receipt SET task_id = ?1",
        params!["task-b"],
    )
    .unwrap();
    drop(con);
    let mut engine = engine_with(&root, FakeGuiObserver::ready(observation("Maraton")));
    let result = engine.verify(&VerificationRequest {
        task_id: "task-a".into(),
        expected_result: "pencere".into(),
        actual_result: "açıldı".into(),
        evidence_ids: vec![evidence.evidence_id],
        rules: vec![VerificationRule::GuiState {
            expected_window: "Maraton".into(),
        }],
    });
    assert_eq!(result.status, VerificationStatus::Failed);
    assert!(!result.verified_success);
}

#[test]
fn sqlite_corruption_is_error_not_verified() {
    let root = temp_root("corrupt");
    let mut engine = engine_with(&root, FakeGuiObserver::ready(observation("Maraton")));
    let _ = engine.collect_gui("task-gui").unwrap();
    drop(engine);
    let db = evidence_db(&root);
    let _ = fs::remove_file(db.with_extension("sqlite3-wal"));
    let _ = fs::remove_file(db.with_extension("sqlite3-shm"));
    fs::write(&db, b"not-a-sqlite-database").unwrap();
    let opened = VerificationEngine::open_with_gui_observer(
        &root,
        Arc::new(FakeGuiObserver::ready(observation("Maraton"))),
    );
    assert!(opened.is_err());
}

#[test]
fn unavailable_gui_collector_is_not_implemented() {
    let root = temp_root("unavailable");
    let mut engine = engine_with(&root, FakeGuiObserver::unavailable("collector yok"));
    let result = engine.verify(&VerificationRequest {
        task_id: "task-gui".into(),
        expected_result: "pencere".into(),
        actual_result: "açıldı".into(),
        evidence_ids: vec![],
        rules: vec![VerificationRule::GuiState {
            expected_window: "Maraton".into(),
        }],
    });
    assert_eq!(result.status, VerificationStatus::NotImplemented);
    assert!(!result.verified_success);
}

#[test]
fn computer_use_is_not_part_of_gui_collector_phase() {
    assert_eq!(
        maraton_verification::GUI_CONTROL_PHASE,
        "phase_12_dependency"
    );
    assert!(maraton_verification::GUI_COLLECTOR_PHASE != "phase_12_dependency");
}
