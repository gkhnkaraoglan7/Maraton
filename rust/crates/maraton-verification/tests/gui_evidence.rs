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
fn computer_use_is_not_part_of_gui_collector_phase() {
    assert_eq!(
        maraton_verification::GUI_CONTROL_PHASE,
        "phase_12_dependency"
    );
    assert!(maraton_verification::GUI_COLLECTOR_PHASE != "phase_12_dependency");
}
