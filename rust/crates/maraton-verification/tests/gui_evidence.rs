use maraton_verification::{
    gui_session_available, sha256_hex, FakeGuiObserver, GuiObservation, HelperLaunchObserver,
    LiveGuiObserver, VerificationEngine, VerificationRequest, VerificationRule, VerificationStatus,
};
use rusqlite::{params, Connection};
use std::cell::{Cell, RefCell};
use std::fs;
use std::ops::Deref;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread;

const TINY_PNG: &[u8] = &[
    0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x48, 0x44, 0x52,
    0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1F, 0x15, 0xC4,
    0x89, 0x00, 0x00, 0x00, 0x0A, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9C, 0x63, 0x00, 0x01, 0x00, 0x00,
    0x05, 0x00, 0x01, 0x0D, 0x0A, 0x2D, 0xB4, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45, 0x4E, 0x44, 0xAE,
    0x42, 0x60, 0x82,
];

static GUI_ENV_LOCK: Mutex<()> = Mutex::new(());
const GUI_ENV_NAMES: [&str; 6] = [
    "MARATON_GUI_COLLECTOR_SOCKET",
    "MARATON_GUI_COLLECTOR_UID",
    "MARATON_GUI_PORTAL_BROKER_SOCKET",
    "MARATON_GUI_PORTAL_BROKER_UID",
    "MARATON_APP_CONFIG",
    "MARATON_GUI_RUNTIME_CONFIG",
];

thread_local! {
    static GUI_ENV_DEPTH: Cell<usize> = const { Cell::new(0) };
    static GUI_ENV_PREVIOUS: RefCell<Vec<(&'static str, Option<std::ffi::OsString>)>> =
        const { RefCell::new(Vec::new()) };
    static GUI_ENV_GUARD: RefCell<Option<MutexGuard<'static, ()>>> = const { RefCell::new(None) };
}

struct GuiEnvIsolation;

impl GuiEnvIsolation {
    fn enter() -> Self {
        GUI_ENV_DEPTH.with(|depth| {
            if depth.get() == 0 {
                let guard = GUI_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
                let mut previous = Vec::with_capacity(GUI_ENV_NAMES.len());
                for env_name in GUI_ENV_NAMES {
                    previous.push((env_name, std::env::var_os(env_name)));
                    std::env::remove_var(env_name);
                }
                GUI_ENV_PREVIOUS.with(|slot| *slot.borrow_mut() = previous);
                GUI_ENV_GUARD.with(|slot| *slot.borrow_mut() = Some(guard));
            }
            depth.set(depth.get() + 1);
        });
        Self
    }
}

impl Drop for GuiEnvIsolation {
    fn drop(&mut self) {
        GUI_ENV_DEPTH.with(|depth| {
            let next = depth.get().saturating_sub(1);
            depth.set(next);
            if next == 0 {
                GUI_ENV_PREVIOUS.with(|slot| {
                    for (name, previous) in slot.borrow_mut().drain(..).rev() {
                        match previous {
                            Some(value) => std::env::set_var(name, value),
                            None => std::env::remove_var(name),
                        }
                    }
                });
                GUI_ENV_GUARD.with(|slot| {
                    slot.borrow_mut().take();
                });
            }
        });
    }
}

struct TempRoot {
    path: PathBuf,
    _env: GuiEnvIsolation,
}

impl Deref for TempRoot {
    type Target = Path;

    fn deref(&self) -> &Self::Target {
        &self.path
    }
}

impl AsRef<Path> for TempRoot {
    fn as_ref(&self) -> &Path {
        &self.path
    }
}

impl Drop for TempRoot {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

fn temp_root(name: &str) -> TempRoot {
    let env = GuiEnvIsolation::enter();
    let path = std::env::temp_dir().join(format!(
        "maraton-gui-ev-{name}-{}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    fs::create_dir_all(path.join("workspace")).unwrap();
    TempRoot { path, _env: env }
}

fn observation(window: &str) -> GuiObservation {
    observation_with_png(window, TINY_PNG)
}

fn observation_with_png(window: &str, png: &[u8]) -> GuiObservation {
    GuiObservation {
        session_id_hash: sha256_hex(b"test-session"),
        collected_at: maraton_verification::now_rfc3339(),
        focused_window: window.into(),
        windows: vec![window.into(), "Other".into()],
        ui_elements: vec!["button:Save".into()],
        screenshot_png: png.to_vec(),
        observation_ok: true,
        failure_reason: None,
    }
}

fn png_with_trailer(trailer: u8) -> Vec<u8> {
    let mut png = TINY_PNG.to_vec();
    png.push(trailer);
    png
}

fn sqlite_count(root: &Path, sql: &str) -> i64 {
    let con = Connection::open(evidence_db(root)).unwrap();
    con.query_row(sql, [], |row| row.get(0)).unwrap()
}

fn helper_module_path() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("helpers/gui_observe.py")
}

fn prepare_private_gui_dir(root: &Path) -> PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let evidence = root.join("evidence");
    fs::create_dir_all(&evidence).unwrap();
    let mut permissions = fs::metadata(&evidence).unwrap().permissions();
    permissions.set_mode(0o700);
    fs::set_permissions(&evidence, permissions).unwrap();
    let gui_dir = evidence.join("gui");
    fs::create_dir_all(&gui_dir).unwrap();
    let mut permissions = fs::metadata(&gui_dir).unwrap().permissions();
    permissions.set_mode(0o700);
    fs::set_permissions(&gui_dir, permissions).unwrap();
    gui_dir
}

fn observation_workspace(gui_dir: &Path, observation_id: &str) -> PathBuf {
    gui_dir.join(observation_id)
}

fn engine_with(root: &Path, observer: FakeGuiObserver) -> VerificationEngine {
    let mut engine = VerificationEngine::open_with_gui_observer(root, Arc::new(observer)).unwrap();
    engine.set_gui_collector_client(None);
    engine.set_gui_portal_broker_client(None);
    engine.allow_insecure_local_gui_storage_for_tests();
    engine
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
    engine.allow_insecure_local_gui_storage_for_tests();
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
    engine.allow_insecure_local_gui_storage_for_tests();
    assert!(engine.collect_gui("task-gui").is_err());
    if gui_dir.exists() {
        let mut restore = fs::metadata(&gui_dir).unwrap().permissions();
        restore.set_mode(0o700);
        let _ = fs::set_permissions(&gui_dir, restore);
        let leftovers: Vec<_> = fs::read_dir(&gui_dir)
            .unwrap()
            .filter_map(|entry| entry.ok())
            .map(|entry| entry.path())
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

#[test]
fn helper_has_no_path_based_capture_create_or_unlink() {
    let source = fs::read_to_string(helper_module_path()).unwrap();
    assert!(!source.contains("def write_exclusive"));
    assert!(!source.contains("def unlink_owned"));
    assert!(!source.contains("def unlink_portal_source_if_same"));
    assert!(!source.contains("def require_private_workspace"));
    assert!(!source.contains("dest.mkdir"));
    assert!(!source.contains("os.unlink"));
    assert!(!source.contains("os.remove"));
    assert!(!source.contains("os.unlinkat"));
    assert!(source.contains("def write_inherited_capture"));
    assert!(source.contains("def capture_link_count_ok"));
    assert!(source.contains("/memfd:"));
    assert!(source.contains("def acquire_portal_screenshot_lock"));
    assert!(source.contains("fcntl.flock"));
    assert!(source.contains("O_NOFOLLOW"));
    assert!(source.contains("F_GET_SEALS"));
    assert!(source.contains("def capture_readable_after_seal"));
    assert!(source.contains("screenshot_name"));
    assert!(!source.contains("screenshot_path"));
}

#[test]
fn preexisting_capture_file_hash_is_unchanged() {
    let root = temp_root("capture-exists");
    let gui_dir = prepare_private_gui_dir(&root);
    let observation_id = "gui-aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
    let workspace = observation_workspace(&gui_dir, observation_id);
    fs::create_dir(&workspace).unwrap();
    use std::os::unix::fs::PermissionsExt;
    let mut permissions = fs::metadata(&workspace).unwrap().permissions();
    permissions.set_mode(0o700);
    fs::set_permissions(&workspace, permissions).unwrap();
    let capture = workspace.join("capture.png");
    fs::write(&capture, b"original-capture-bytes").unwrap();
    let before = sha256_hex(&fs::read(&capture).unwrap());
    let mut engine =
        VerificationEngine::open_with_gui_observer(&root, Arc::new(HelperLaunchObserver)).unwrap();
    engine.allow_insecure_local_gui_storage_for_tests();
    engine.force_gui_observation_id(observation_id);
    assert!(engine.collect_gui("task-gui").is_err());
    assert_eq!(sha256_hex(&fs::read(&capture).unwrap()), before);
    assert_eq!(fs::read(&capture).unwrap(), b"original-capture-bytes");
}

#[test]
fn capture_symlink_target_hash_is_unchanged() {
    let root = temp_root("capture-symlink");
    let gui_dir = prepare_private_gui_dir(&root);
    let victim = root.join("victim.bin");
    fs::write(&victim, b"original-symlink-target").unwrap();
    let before = sha256_hex(&fs::read(&victim).unwrap());
    let observation_id = "gui-bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
    let workspace = observation_workspace(&gui_dir, observation_id);
    std::os::unix::fs::symlink(&victim, &workspace).unwrap();
    let mut engine =
        VerificationEngine::open_with_gui_observer(&root, Arc::new(HelperLaunchObserver)).unwrap();
    engine.allow_insecure_local_gui_storage_for_tests();
    engine.force_gui_observation_id(observation_id);
    assert!(engine.collect_gui("task-gui").is_err());
    assert_eq!(sha256_hex(&fs::read(&victim).unwrap()), before);
    assert_eq!(fs::read(&victim).unwrap(), b"original-symlink-target");
    assert!(fs::symlink_metadata(&workspace)
        .unwrap()
        .file_type()
        .is_symlink());
}

#[test]
fn concurrent_gui_collectors_keep_distinct_screenshot_hashes() {
    let root = temp_root("concurrent-ok");
    let png_a = png_with_trailer(1);
    let png_b = png_with_trailer(2);
    let mut engine_a = engine_with(
        &root,
        FakeGuiObserver::ready(observation_with_png("Window A", &png_a)),
    );
    let mut engine_b = engine_with(
        &root,
        FakeGuiObserver::ready(observation_with_png("Window B", &png_b)),
    );
    let handle_a = thread::spawn(move || engine_a.collect_gui("task-a"));
    let handle_b = thread::spawn(move || engine_b.collect_gui("task-b"));
    let evidence_a = handle_a.join().unwrap().unwrap();
    let evidence_b = handle_b.join().unwrap().unwrap();
    let path_a = root.join(evidence_a.content_ref.clone().unwrap());
    let path_b = root.join(evidence_b.content_ref.clone().unwrap());
    assert_ne!(path_a, path_b);
    assert_eq!(fs::read(&path_a).unwrap(), png_a);
    assert_eq!(fs::read(&path_b).unwrap(), png_b);
    assert_eq!(
        evidence_a
            .metadata
            .get("screenshot_hash")
            .and_then(|value| value.as_str())
            .unwrap(),
        sha256_hex(&png_a)
    );
    assert_eq!(
        evidence_b
            .metadata
            .get("screenshot_hash")
            .and_then(|value| value.as_str())
            .unwrap(),
        sha256_hex(&png_b)
    );
    assert_ne!(
        evidence_a.metadata.get("screenshot_hash"),
        evidence_b.metadata.get("screenshot_hash")
    );
    assert_eq!(sqlite_count(&root, "SELECT COUNT(*) FROM evidence"), 2);
    assert_eq!(
        sqlite_count(&root, "SELECT COUNT(*) FROM gui_observation_receipt"),
        2
    );
}

#[test]
fn failed_concurrent_collector_does_not_remove_successful_screenshot() {
    let root = temp_root("concurrent-fail");
    let png_ok = png_with_trailer(3);
    let mut engine_ok = engine_with(
        &root,
        FakeGuiObserver::ready(observation_with_png("Window OK", &png_ok)),
    );
    let mut engine_fail = engine_with(&root, FakeGuiObserver::unavailable("ekran yok"));
    let handle_ok = thread::spawn(move || engine_ok.collect_gui("task-ok"));
    let handle_fail = thread::spawn(move || engine_fail.collect_gui("task-fail"));
    let evidence_ok = handle_ok.join().unwrap().unwrap();
    assert!(handle_fail.join().unwrap().is_err());
    let screenshot = root.join(evidence_ok.content_ref.clone().unwrap());
    assert_eq!(fs::read(&screenshot).unwrap(), png_ok);
    assert_eq!(
        evidence_ok
            .metadata
            .get("screenshot_hash")
            .and_then(|value| value.as_str())
            .unwrap(),
        sha256_hex(&png_ok)
    );
    assert_eq!(sqlite_count(&root, "SELECT COUNT(*) FROM evidence"), 1);
    assert_eq!(
        sqlite_count(&root, "SELECT COUNT(*) FROM gui_observation_receipt"),
        1
    );
}

#[test]
fn concurrent_capture_cleanup_does_not_delete_other_observation_file() {
    let root = temp_root("capture-isolation");
    let png_a = png_with_trailer(6);
    let png_b = png_with_trailer(7);
    let mut engine_a = engine_with(
        &root,
        FakeGuiObserver::ready(observation_with_png("Window A", &png_a)),
    );
    let mut engine_b = engine_with(
        &root,
        FakeGuiObserver::ready(observation_with_png("Window B", &png_b)),
    );
    let kept_a = engine_a.collect_gui("task-a").unwrap();
    let kept_b = engine_b.collect_gui("task-b").unwrap();
    let path_a = root.join(kept_a.content_ref.clone().unwrap());
    let path_b = root.join(kept_b.content_ref.clone().unwrap());
    let hash_b = sha256_hex(&fs::read(&path_b).unwrap());
    let mut engine_fail = engine_with(&root, FakeGuiObserver::failing("temizlik denemesi"));
    assert!(engine_fail.collect_gui("task-fail").is_err());
    assert_eq!(sha256_hex(&fs::read(&path_b).unwrap()), hash_b);
    assert_eq!(fs::read(&path_a).unwrap(), png_a);
    assert_eq!(fs::read(&path_b).unwrap(), png_b);
}

#[test]
fn final_gui_audit_failure_rolls_back_only_that_observation() {
    let root = temp_root("audit-rollback");
    let png_keep = png_with_trailer(4);
    let png_fail = png_with_trailer(5);
    let mut engine = engine_with(
        &root,
        FakeGuiObserver::ready(observation_with_png("Keep", &png_keep)),
    );
    let kept = engine.collect_gui("task-keep").unwrap();
    let kept_path = root.join(kept.content_ref.clone().unwrap());
    let kept_hash = sha256_hex(&fs::read(&kept_path).unwrap());
    let mut engine = engine_with(
        &root,
        FakeGuiObserver::ready(observation_with_png("Fail", &png_fail)),
    );
    engine.fail_next_gui_collected_audit();
    assert!(engine.collect_gui("task-fail").is_err());
    assert!(kept_path.is_file());
    assert_eq!(sha256_hex(&fs::read(&kept_path).unwrap()), kept_hash);
    let kept_dir = kept_path.parent().unwrap().to_path_buf();
    let leftovers: Vec<_> = fs::read_dir(root.join("evidence").join("gui"))
        .unwrap()
        .filter_map(|entry| entry.ok())
        .map(|entry| entry.path())
        .filter(|path| path != &kept_dir)
        .collect();
    assert!(
        leftovers.is_empty(),
        "rollback sonrası artık dosya kaldı: {leftovers:?}"
    );
    assert_eq!(sqlite_count(&root, "SELECT COUNT(*) FROM evidence"), 1);
    assert_eq!(
        sqlite_count(&root, "SELECT COUNT(*) FROM gui_observation_receipt"),
        1
    );
    let mut engine = engine_with(
        &root,
        FakeGuiObserver::ready(observation_with_png("Keep", &png_keep)),
    );
    let kept_verify = engine.verify(&VerificationRequest {
        task_id: "task-keep".into(),
        expected_result: "pencere".into(),
        actual_result: "açıldı".into(),
        evidence_ids: vec![kept.evidence_id],
        rules: vec![VerificationRule::GuiState {
            expected_window: "Keep".into(),
        }],
    });
    assert_eq!(kept_verify.status, VerificationStatus::Verified);
    let failed_verify = engine.verify(&VerificationRequest {
        task_id: "task-fail".into(),
        expected_result: "pencere".into(),
        actual_result: "açıldı".into(),
        evidence_ids: vec![],
        rules: vec![VerificationRule::GuiState {
            expected_window: "Fail".into(),
        }],
    });
    assert_ne!(failed_verify.status, VerificationStatus::Verified);
    assert!(!failed_verify.verified_success);
}

#[test]
fn helper_engine_preexisting_capture_file_is_preserved() {
    let root = temp_root("engine-capture-exists");
    let observation_id = "gui-11111111111111111111111111111111";
    let gui_dir = prepare_private_gui_dir(&root);
    let workspace = observation_workspace(&gui_dir, observation_id);
    fs::create_dir(&workspace).unwrap();
    use std::os::unix::fs::PermissionsExt;
    let mut permissions = fs::metadata(&workspace).unwrap().permissions();
    permissions.set_mode(0o700);
    fs::set_permissions(&workspace, permissions).unwrap();
    let capture = workspace.join("capture.png");
    fs::write(&capture, b"preexisting-capture-bytes").unwrap();
    let before = sha256_hex(&fs::read(&capture).unwrap());
    let mut engine =
        VerificationEngine::open_with_gui_observer(&root, Arc::new(HelperLaunchObserver)).unwrap();
    engine.allow_insecure_local_gui_storage_for_tests();
    engine.force_gui_observation_id(observation_id);
    assert!(engine.collect_gui("task-gui").is_err());
    assert!(capture.is_file());
    assert_eq!(sha256_hex(&fs::read(&capture).unwrap()), before);
    assert_eq!(fs::read(&capture).unwrap(), b"preexisting-capture-bytes");
    assert_eq!(sqlite_count(&root, "SELECT COUNT(*) FROM evidence"), 0);
    assert_eq!(
        sqlite_count(&root, "SELECT COUNT(*) FROM gui_observation_receipt"),
        0
    );
}

#[test]
fn helper_engine_preexisting_capture_symlink_is_preserved() {
    let root = temp_root("engine-capture-symlink");
    let observation_id = "gui-22222222222222222222222222222222";
    let gui_dir = prepare_private_gui_dir(&root);
    let victim = root.join("victim-capture.bin");
    fs::write(&victim, b"symlink-target-bytes").unwrap();
    let before = sha256_hex(&fs::read(&victim).unwrap());
    let workspace = observation_workspace(&gui_dir, observation_id);
    std::os::unix::fs::symlink(&victim, &workspace).unwrap();
    let mut engine =
        VerificationEngine::open_with_gui_observer(&root, Arc::new(HelperLaunchObserver)).unwrap();
    engine.allow_insecure_local_gui_storage_for_tests();
    engine.force_gui_observation_id(observation_id);
    assert!(engine.collect_gui("task-gui").is_err());
    assert!(fs::symlink_metadata(&workspace)
        .unwrap()
        .file_type()
        .is_symlink());
    assert_eq!(sha256_hex(&fs::read(&victim).unwrap()), before);
    assert_eq!(fs::read(&victim).unwrap(), b"symlink-target-bytes");
    assert_eq!(sqlite_count(&root, "SELECT COUNT(*) FROM evidence"), 0);
}

#[test]
fn helper_write_failure_does_not_unlink_replacement() {
    use std::os::unix::fs::PermissionsExt;
    let root = temp_root("helper-write-inode");
    let target = root.join("owned-write.bin");
    fs::write(&target, b"replacement-inode-bytes").unwrap();
    let mut permissions = fs::metadata(&target).unwrap().permissions();
    permissions.set_mode(0o600);
    fs::set_permissions(&target, permissions).unwrap();
    let output = Command::new("/usr/bin/python3")
        .arg("-c")
        .arg(
            r#"
import importlib.util, os, sys
spec = importlib.util.spec_from_file_location("gui_observe", sys.argv[1])
mod = importlib.util.module_from_spec(spec)
spec.loader.exec_module(mod)
def boom(fd, data):
    raise OSError("injected write failure")
os.write = boom
fd = os.open(sys.argv[2], os.O_RDWR)
try:
    mod.write_inherited_capture(f"/proc/self/fd/{fd}", b"created-by-helper")
except SystemExit as exc:
    raise SystemExit(exc.code or 2)
finally:
    os.close(fd)
"#,
        )
        .arg(helper_module_path())
        .arg(&target)
        .output()
        .unwrap();
    assert!(
        !output.status.success(),
        "helper yazma hatası başarısız olmalı: {}",
        String::from_utf8_lossy(&output.stdout)
    );
    assert!(target.is_file(), "helper yazma hatası dosyayı silmemeli");
}

#[test]
fn gui_rollback_failure_is_not_silenced() {
    let root = temp_root("rollback-fail");
    let mut engine = engine_with(&root, FakeGuiObserver::ready(observation("Maraton")));
    engine.fail_next_gui_collected_audit();
    engine.fail_next_gui_rollback();
    let error = engine.collect_gui("task-gui").unwrap_err();
    assert!(
        error.to_string().contains("rollback"),
        "rollback hatası görünür olmalı: {error}"
    );
    let leftovers: Vec<_> = fs::read_dir(root.join("evidence").join("gui"))
        .map(|entries| {
            entries
                .filter_map(|entry| entry.ok())
                .map(|entry| entry.path())
                .collect()
        })
        .unwrap_or_default();
    assert!(
        leftovers.is_empty(),
        "rollback hatasında screenshot kalmamalı: {leftovers:?}"
    );
    let audits = engine.audit_records().unwrap();
    assert!(
        audits
            .iter()
            .any(|record| record.event == "evidence_rollback_failed"),
        "rollback hatası audit kaydına yazılmalı"
    );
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
fn live_engine_preexisting_capture_file_is_preserved() {
    assert!(
        gui_session_available(),
        "LiveGuiObserver testi GUI oturumu gerektirir"
    );
    let root = temp_root("live-capture-exists");
    let observation_id = "gui-33333333333333333333333333333333";
    let gui_dir = prepare_private_gui_dir(&root);
    let workspace = observation_workspace(&gui_dir, observation_id);
    fs::create_dir(&workspace).unwrap();
    use std::os::unix::fs::PermissionsExt;
    let mut permissions = fs::metadata(&workspace).unwrap().permissions();
    permissions.set_mode(0o700);
    fs::set_permissions(&workspace, permissions).unwrap();
    let capture = workspace.join("capture.png");
    fs::write(&capture, b"live-preexisting-capture-bytes").unwrap();
    let before = sha256_hex(&fs::read(&capture).unwrap());
    let mut engine =
        VerificationEngine::open_with_gui_observer(&root, Arc::new(LiveGuiObserver::new()))
            .unwrap();
    engine.allow_insecure_local_gui_storage_for_tests();
    engine.force_gui_observation_id(observation_id);
    assert!(engine.collect_gui("task-gui").is_err());
    assert!(capture.is_file());
    assert_eq!(sha256_hex(&fs::read(&capture).unwrap()), before);
    assert_eq!(
        fs::read(&capture).unwrap(),
        b"live-preexisting-capture-bytes"
    );
    assert_eq!(sqlite_count(&root, "SELECT COUNT(*) FROM evidence"), 0);
    assert_eq!(
        sqlite_count(&root, "SELECT COUNT(*) FROM gui_observation_receipt"),
        0
    );
}

#[test]
fn live_engine_preexisting_capture_symlink_is_preserved() {
    assert!(
        gui_session_available(),
        "LiveGuiObserver testi GUI oturumu gerektirir"
    );
    let root = temp_root("live-capture-symlink");
    let observation_id = "gui-44444444444444444444444444444444";
    let gui_dir = prepare_private_gui_dir(&root);
    let victim = root.join("live-victim-capture.bin");
    fs::write(&victim, b"live-symlink-target-bytes").unwrap();
    let before = sha256_hex(&fs::read(&victim).unwrap());
    let workspace = observation_workspace(&gui_dir, observation_id);
    std::os::unix::fs::symlink(&victim, &workspace).unwrap();
    let mut engine =
        VerificationEngine::open_with_gui_observer(&root, Arc::new(LiveGuiObserver::new()))
            .unwrap();
    engine.allow_insecure_local_gui_storage_for_tests();
    engine.force_gui_observation_id(observation_id);
    assert!(engine.collect_gui("task-gui").is_err());
    assert!(fs::symlink_metadata(&workspace)
        .unwrap()
        .file_type()
        .is_symlink());
    assert_eq!(sha256_hex(&fs::read(&victim).unwrap()), before);
    assert_eq!(fs::read(&victim).unwrap(), b"live-symlink-target-bytes");
    assert_eq!(sqlite_count(&root, "SELECT COUNT(*) FROM evidence"), 0);
}

#[test]
fn concurrent_foreign_capture_file_is_preserved() {
    let root = temp_root("foreign-capture");
    let gui_dir = prepare_private_gui_dir(&root);
    let foreign_id = "gui-55555555555555555555555555555555";
    let foreign_dir = observation_workspace(&gui_dir, foreign_id);
    fs::create_dir(&foreign_dir).unwrap();
    use std::os::unix::fs::PermissionsExt;
    let mut permissions = fs::metadata(&foreign_dir).unwrap().permissions();
    permissions.set_mode(0o700);
    fs::set_permissions(&foreign_dir, permissions).unwrap();
    let foreign = foreign_dir.join("capture.png");
    fs::write(&foreign, b"foreign-process-capture").unwrap();
    let before = sha256_hex(&fs::read(&foreign).unwrap());
    let observation_id = "gui-66666666666666666666666666666666";
    let owned_dir = observation_workspace(&gui_dir, observation_id);
    fs::create_dir(&owned_dir).unwrap();
    let mut permissions = fs::metadata(&owned_dir).unwrap().permissions();
    permissions.set_mode(0o700);
    fs::set_permissions(&owned_dir, permissions).unwrap();
    let owned = owned_dir.join("capture.png");
    fs::write(&owned, b"owned-preexisting").unwrap();
    let mut engine =
        VerificationEngine::open_with_gui_observer(&root, Arc::new(HelperLaunchObserver)).unwrap();
    engine.allow_insecure_local_gui_storage_for_tests();
    engine.force_gui_observation_id(observation_id);
    assert!(engine.collect_gui("task-gui").is_err());
    assert_eq!(sha256_hex(&fs::read(&foreign).unwrap()), before);
    assert_eq!(fs::read(&foreign).unwrap(), b"foreign-process-capture");
    assert_eq!(fs::read(&owned).unwrap(), b"owned-preexisting");
}

#[test]
fn other_process_exclusive_create_keeps_existing_capture() {
    let root = temp_root("other-process-create");
    let gui_dir = prepare_private_gui_dir(&root);
    let observation_id = "gui-77777777777777777777777777777777";
    let workspace = observation_workspace(&gui_dir, observation_id);
    fs::create_dir(&workspace).unwrap();
    use std::os::unix::fs::PermissionsExt;
    let mut permissions = fs::metadata(&workspace).unwrap().permissions();
    permissions.set_mode(0o700);
    fs::set_permissions(&workspace, permissions).unwrap();
    let capture = workspace.join("capture.png");
    fs::write(&capture, b"first-process-bytes").unwrap();
    let before = sha256_hex(&fs::read(&capture).unwrap());
    let capture_clone = capture.clone();
    let handle = thread::spawn(move || {
        Command::new("/usr/bin/python3")
            .arg("-c")
            .arg(
                r#"
import os, sys
flags = os.O_WRONLY | os.O_CREAT | os.O_EXCL | getattr(os, "O_NOFOLLOW", 0)
try:
    fd = os.open(sys.argv[1], flags, 0o600)
except OSError:
    raise SystemExit(2)
os.write(fd, b"second-process-bytes")
os.close(fd)
"#,
            )
            .arg(capture_clone)
            .status()
            .unwrap()
    });
    let mut engine =
        VerificationEngine::open_with_gui_observer(&root, Arc::new(HelperLaunchObserver)).unwrap();
    engine.allow_insecure_local_gui_storage_for_tests();
    engine.force_gui_observation_id(observation_id);
    assert!(engine.collect_gui("task-gui").is_err());
    assert!(!handle.join().unwrap().success());
    assert_eq!(sha256_hex(&fs::read(&capture).unwrap()), before);
    assert_eq!(fs::read(&capture).unwrap(), b"first-process-bytes");
}

#[test]
fn observe_cleanup_failure_is_audited() {
    let root = temp_root("cleanup-audit");
    let mut engine = engine_with(
        &root,
        FakeGuiObserver::failing("GUI capture temizlenemedi: GUI dosyası temizlenemedi"),
    );
    assert!(engine.collect_gui("task-gui").is_err());
    let audits = engine.audit_records().unwrap();
    assert!(
        audits
            .iter()
            .any(|record| record.event == "evidence_cleanup_failed"),
        "cleanup hatası audit kaydına yazılmalı"
    );
    assert!(
        audits
            .iter()
            .any(|record| record.event == "evidence_rejected"),
        "collector hatası audit kaydına yazılmalı"
    );
    assert_eq!(sqlite_count(&root, "SELECT COUNT(*) FROM evidence"), 0);
    assert_eq!(
        sqlite_count(&root, "SELECT COUNT(*) FROM gui_observation_receipt"),
        0
    );
}

#[test]
fn failed_helper_collect_does_not_remove_other_observation_screenshot() {
    let root = temp_root("keep-other-shot");
    let png_keep = png_with_trailer(9);
    let mut keeper = engine_with(
        &root,
        FakeGuiObserver::ready(observation_with_png("Keep Window", &png_keep)),
    );
    let kept = keeper.collect_gui("task-keep").unwrap();
    let kept_path = root.join(kept.content_ref.clone().unwrap());
    let kept_hash = sha256_hex(&fs::read(&kept_path).unwrap());
    let observation_id = "gui-88888888888888888888888888888888";
    let gui_dir = root.join("evidence").join("gui");
    let workspace = observation_workspace(&gui_dir, observation_id);
    fs::create_dir(&workspace).unwrap();
    use std::os::unix::fs::PermissionsExt;
    let mut permissions = fs::metadata(&workspace).unwrap().permissions();
    permissions.set_mode(0o700);
    fs::set_permissions(&workspace, permissions).unwrap();
    let capture = workspace.join("capture.png");
    fs::write(&capture, b"preexisting-other-flow").unwrap();
    let mut engine =
        VerificationEngine::open_with_gui_observer(&root, Arc::new(HelperLaunchObserver)).unwrap();
    engine.allow_insecure_local_gui_storage_for_tests();
    engine.force_gui_observation_id(observation_id);
    assert!(engine.collect_gui("task-fail").is_err());
    assert!(kept_path.is_file());
    assert_eq!(sha256_hex(&fs::read(&kept_path).unwrap()), kept_hash);
    assert_eq!(fs::read(&capture).unwrap(), b"preexisting-other-flow");
    assert_eq!(sqlite_count(&root, "SELECT COUNT(*) FROM evidence"), 1);
    assert_eq!(
        sqlite_count(&root, "SELECT COUNT(*) FROM gui_observation_receipt"),
        1
    );
}

#[test]
fn observation_workspace_mode_owner_and_capture_mode() {
    use std::os::unix::fs::PermissionsExt;
    let root = temp_root("workspace-mode");
    let mut engine = engine_with(&root, FakeGuiObserver::ready(observation("Maraton")));
    let evidence = engine.collect_gui("task-gui").unwrap();
    let screenshot = root.join(evidence.content_ref.clone().unwrap());
    let workspace = screenshot.parent().unwrap();
    let gui_dir = workspace.parent().unwrap();
    use std::os::unix::fs::MetadataExt;
    let dir_meta = fs::symlink_metadata(workspace).unwrap();
    assert!(dir_meta.is_dir());
    assert!(!dir_meta.file_type().is_symlink());
    assert_eq!(dir_meta.permissions().mode() & 0o777, 0o700);
    assert_eq!(dir_meta.uid(), libc_uid());
    let shot_meta = fs::metadata(&screenshot).unwrap();
    assert_eq!(shot_meta.permissions().mode() & 0o777, 0o600);
    let gui_meta = fs::metadata(gui_dir).unwrap();
    assert_eq!(gui_meta.permissions().mode() & 0o777, 0o700);
    assert_eq!(gui_meta.uid(), dir_meta.uid());
}

fn libc_uid() -> u32 {
    use std::os::unix::fs::MetadataExt;
    std::fs::metadata("/proc/self").unwrap().uid()
}

#[test]
fn collect_gui_fails_closed_without_separate_uid_collector() {
    let root = temp_root("fail-closed-no-collector");
    let mut engine = VerificationEngine::open_with_gui_observer(
        &root,
        Arc::new(FakeGuiObserver::ready(observation("Maraton"))),
    )
    .unwrap();
    let err = engine.collect_gui("task-no-collector").unwrap_err();
    assert!(
        matches!(err, maraton_verification::VerificationError::Security(_)),
        "ayrı UID collector olmadan yerel depolama reddedilmeli: {err}"
    );
    assert_eq!(sqlite_count(&root, "SELECT COUNT(*) FROM evidence"), 0);
    assert_eq!(
        sqlite_count(&root, "SELECT COUNT(*) FROM gui_observation_receipt"),
        0
    );
    let audits = engine.audit_records().unwrap();
    assert!(audits
        .iter()
        .any(|record| record.event == "evidence_rejected"));
}

#[test]
fn different_uid_process_cannot_access_observation_workspace() {
    use std::os::unix::fs::MetadataExt;
    let collector_dir = Path::new("/var/lib/maraton-gui-collector");
    if let Ok(meta) = fs::symlink_metadata(collector_dir) {
        if meta.uid() != libc_uid() {
            let err = fs::read_dir(collector_dir).unwrap_err();
            assert_eq!(
                err.kind(),
                std::io::ErrorKind::PermissionDenied,
                "farklı UID'deki collector deposuna erişim reddedilmeli"
            );
            let probe = fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(collector_dir.join("unauthorized-probe"));
            assert_eq!(
                probe.unwrap_err().kind(),
                std::io::ErrorKind::PermissionDenied
            );
            return;
        }
    }
    let root = temp_root("other-uid");
    let mut engine = engine_with(&root, FakeGuiObserver::ready(observation("Maraton")));
    let evidence = engine.collect_gui("task-gui").unwrap();
    let screenshot = root.join(evidence.content_ref.clone().unwrap());
    let workspace = screenshot.parent().unwrap().to_path_buf();
    let before = sha256_hex(&fs::read(&screenshot).unwrap());
    let output = Command::new("/usr/bin/python3")
        .arg("-c")
        .arg(
            r#"
import os, subprocess, sys
path = sys.argv[1]
secret = sys.argv[2]
owner = os.stat(path).st_uid
switched = False
errors = []
for cmd in (
    ["setpriv", "--reuid=nobody", "--regid=nogroup", "--clear-groups", "id", "-u"],
):
    try:
        probe = subprocess.run(cmd, capture_output=True, text=True)
        if probe.returncode == 0 and probe.stdout.strip() not in {"", str(owner)}:
            switched = True
            break
        errors.append(probe.stderr.strip() or probe.stdout.strip() or f"exit {probe.returncode}")
    except FileNotFoundError as exc:
        errors.append(str(exc))
try:
    os.setuid(65534)
    if os.getuid() != owner:
        switched = True
except OSError as exc:
    errors.append(str(exc))
if not switched:
    print("UNVERIFIED: farklı UID süreci başlatılamadı: " + "; ".join(errors))
    raise SystemExit(3)
try:
    os.listdir(path)
    raise SystemExit(1)
except PermissionError:
    pass
try:
    os.rename(secret, secret + ".moved")
    raise SystemExit(2)
except PermissionError:
    pass
print("different-uid-denied")
"#,
        )
        .arg(&workspace)
        .arg(&screenshot)
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        output.status.success() && stdout.contains("different-uid-denied"),
        "UNVERIFIED veya başarısız farklı UID testi: status={:?} stdout={stdout} stderr={stderr}",
        output.status.code()
    );
    assert_eq!(sha256_hex(&fs::read(&screenshot).unwrap()), before);
}

#[test]
fn same_uid_attacker_process_can_mutate_observation_workspace() {
    let root = temp_root("same-uid-attack");
    let mut engine = engine_with(&root, FakeGuiObserver::ready(observation("Maraton")));
    let evidence = engine.collect_gui("task-gui").unwrap();
    let screenshot = root.join(evidence.content_ref.clone().unwrap());
    let workspace = screenshot.parent().unwrap().to_path_buf();
    let before = sha256_hex(&fs::read(&screenshot).unwrap());
    let output = Command::new("/usr/bin/python3")
        .arg("-c")
        .arg(
            r#"
import os, sys
workspace = sys.argv[1]
secret = sys.argv[2]
assert os.getuid() == os.stat(workspace).st_uid
os.listdir(workspace)
fd = os.open(secret, os.O_WRONLY)
os.write(fd, b"same-uid-attacker-bytes")
os.close(fd)
print("same-uid-mutated")
"#,
        )
        .arg(&workspace)
        .arg(&screenshot)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "aynı UID saldırgan süreci çalışmadı: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_ne!(
        sha256_hex(&fs::read(&screenshot).unwrap()),
        before,
        "aynı UID saldırganı dosyayı değiştirebildi; bu koruma kanıtı değildir"
    );
}

#[test]
fn same_uid_attacker_cannot_mutate_protected_collector_files() {
    use std::os::unix::fs::MetadataExt;
    let collector_dir = Path::new("/var/lib/maraton-gui-collector");
    if let Ok(meta) = fs::symlink_metadata(collector_dir) {
        if meta.uid() != libc_uid() {
            let output = Command::new("/usr/bin/python3")
                .arg("-c")
                .arg(
                    r#"
import os, sys
protected = sys.argv[1]
assert os.getuid() != os.stat(protected).st_uid
try:
    os.listdir(protected)
    raise SystemExit(1)
except PermissionError:
    pass
try:
    fd = os.open(os.path.join(protected, "tamper-probe"), os.O_WRONLY | os.O_CREAT, 0o600)
    os.close(fd)
    raise SystemExit(2)
except PermissionError:
    pass
try:
    os.unlink(os.path.join(protected, "tamper-probe"))
    raise SystemExit(3)
except PermissionError:
    pass
print("protected-collector-denied")
"#,
                )
                .arg(collector_dir)
                .output()
                .unwrap();
            let stdout = String::from_utf8_lossy(&output.stdout);
            let stderr = String::from_utf8_lossy(&output.stderr);
            assert!(
                output.status.success() && stdout.contains("protected-collector-denied"),
                "aynı UID saldırganı korunan collector deposuna erişebildi: stdout={stdout} stderr={stderr}"
            );
            return;
        }
    }
    let root = temp_root("same-uid-protect");
    let mut engine = engine_with(&root, FakeGuiObserver::ready(observation("Maraton")));
    let evidence = engine.collect_gui("task-gui").unwrap();
    let screenshot = root.join(evidence.content_ref.clone().unwrap());
    let workspace = screenshot.parent().unwrap().to_path_buf();
    let before = sha256_hex(&fs::read(&screenshot).unwrap());
    let output = Command::new("/usr/bin/python3")
        .arg("-c")
        .arg(
            r#"
import os, sys
workspace = sys.argv[1]
secret = sys.argv[2]
try:
    os.listdir(workspace)
except PermissionError:
    print("list-denied")
    raise SystemExit(0)
try:
    fd = os.open(secret, os.O_WRONLY)
except PermissionError:
    print("write-denied")
    raise SystemExit(0)
os.write(fd, b"blocked")
os.close(fd)
raise SystemExit(1)
"#,
        )
        .arg(&workspace)
        .arg(&screenshot)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "aynı UID saldırganı korunan collector alanını değiştirebildi veya erişebildi: stdout={} stderr={}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(sha256_hex(&fs::read(&screenshot).unwrap()), before);
}

#[test]
fn helper_rejects_workspace_path_instead_of_capture_descriptor() {
    let root = temp_root("helper-path-argv");
    let gui_dir = prepare_private_gui_dir(&root);
    let observation_id = "gui-99999999999999999999999999999999";
    let workspace = observation_workspace(&gui_dir, observation_id);
    fs::create_dir(&workspace).unwrap();
    let capture = workspace.join("capture.png");
    fs::write(&capture, b"do-not-touch").unwrap();
    let before = sha256_hex(&fs::read(&capture).unwrap());
    let output = Command::new("/usr/bin/python3")
        .arg(helper_module_path())
        .arg(&workspace)
        .arg(observation_id)
        .arg(&capture)
        .output()
        .unwrap();
    assert!(!output.status.success());
    assert_eq!(sha256_hex(&fs::read(&capture).unwrap()), before);
    assert_eq!(fs::read(&capture).unwrap(), b"do-not-touch");
}

#[test]
fn helper_write_uses_inherited_descriptor_not_workspace_path() {
    use std::os::unix::fs::PermissionsExt;
    let root = temp_root("helper-fd");
    let target = root.join("owned-fd.bin");
    {
        let file = fs::File::create(&target).unwrap();
        let mut permissions = file.metadata().unwrap().permissions();
        permissions.set_mode(0o600);
        file.set_permissions(permissions).unwrap();
    }
    let output = Command::new("/usr/bin/python3")
        .arg("-c")
        .arg(
            r#"
import importlib.util, os, sys
spec = importlib.util.spec_from_file_location("gui_observe", sys.argv[1])
mod = importlib.util.module_from_spec(spec)
spec.loader.exec_module(mod)
fd = os.open(sys.argv[2], os.O_RDWR)
try:
    mod.write_inherited_capture(f"/proc/self/fd/{fd}", b"\x89PNG\r\n\x1a\nfd-bytes")
finally:
    os.close(fd)
print("wrote-fd")
"#,
        )
        .arg(helper_module_path())
        .arg(&target)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "descriptor yazımı başarısız: {}",
        String::from_utf8_lossy(&output.stdout)
    );
    assert_eq!(fs::read(&target).unwrap(), b"\x89PNG\r\n\x1a\nfd-bytes");
}

#[test]
fn helper_failure_does_not_delete_capture_or_foreign_file() {
    let root = temp_root("helper-fail-keep");
    let foreign = root.join("foreign.bin");
    fs::write(&foreign, b"foreign-bytes").unwrap();
    let before = sha256_hex(&fs::read(&foreign).unwrap());
    let output = Command::new("/usr/bin/python3")
        .arg(helper_module_path())
        .arg("gui-aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa")
        .arg("/proc/self/fd/99")
        .output()
        .unwrap();
    assert!(!output.status.success());
    assert_eq!(sha256_hex(&fs::read(&foreign).unwrap()), before);
}

#[test]
fn restart_detects_incomplete_and_unbound_gui_workspaces() {
    let root = temp_root("restart-orphan");
    let mut engine = engine_with(&root, FakeGuiObserver::ready(observation("Maraton")));
    let evidence = engine.collect_gui("task-gui").unwrap();
    let screenshot = root.join(evidence.content_ref.clone().unwrap());
    let observation_id = evidence
        .metadata
        .get("observation_id")
        .and_then(|value| value.as_str())
        .unwrap()
        .to_string();
    fs::remove_file(&screenshot).unwrap();
    drop(engine);
    let engine = engine_with(&root, FakeGuiObserver::ready(observation("Maraton")));
    assert!(
        engine
            .gui_orphan_observations()
            .iter()
            .any(|item| item == &observation_id),
        "restart sonrası kayıp screenshot orphan olarak görünmeli: {:?}",
        engine.gui_orphan_observations()
    );
    let leftover = root
        .join("evidence")
        .join("gui")
        .join("gui-bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb");
    fs::create_dir_all(&leftover).unwrap();
    fs::write(leftover.join("capture.png"), b"partial").unwrap();
    drop(engine);
    let engine = engine_with(&root, FakeGuiObserver::ready(observation("Maraton")));
    assert!(engine
        .gui_orphan_observations()
        .iter()
        .any(|item| item == "gui-bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb"));
    assert!(screenshot.parent().unwrap().exists() || !screenshot.exists());
}

#[test]
fn cleanup_replaced_name_does_not_delete_foreign_observation_file() {
    let root = temp_root("cleanup-replace");
    let png_keep = png_with_trailer(11);
    let mut keeper = engine_with(
        &root,
        FakeGuiObserver::ready(observation_with_png("Keep", &png_keep)),
    );
    let kept = keeper.collect_gui("task-keep").unwrap();
    let kept_path = root.join(kept.content_ref.clone().unwrap());
    let kept_hash = sha256_hex(&fs::read(&kept_path).unwrap());
    let mut failing = engine_with(&root, FakeGuiObserver::failing("collector çöktü"));
    assert!(failing.collect_gui("task-fail").is_err());
    assert_eq!(sha256_hex(&fs::read(&kept_path).unwrap()), kept_hash);
    assert_eq!(fs::read(&kept_path).unwrap(), png_keep);
}

#[test]
fn stale_helper_observation_id_is_rejected() {
    let output = Command::new("/usr/bin/python3")
        .arg("-c")
        .arg(
            r#"
import importlib.util, sys
spec = importlib.util.spec_from_file_location("gui_observe", sys.argv[1])
mod = importlib.util.module_from_spec(spec)
spec.loader.exec_module(mod)
sys.argv = ["gui_observe.py", "gui-cccccccccccccccccccccccccccccccc", "/tmp/not-a-fd"]
try:
    mod.main()
except SystemExit as exc:
    raise SystemExit(exc.code or 2)
"#,
        )
        .arg(helper_module_path())
        .output()
        .unwrap();
    assert!(!output.status.success());
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        stdout.contains("capture descriptor geçersiz") || stdout.contains("observation"),
        "eski veya geçersiz helper yanıtı reddedilmeli: {stdout}"
    );
}

#[test]
fn cleanup_failure_does_not_verify() {
    let root = temp_root("cleanup-no-verify");
    let mut engine = engine_with(
        &root,
        FakeGuiObserver::failing("GUI capture temizlenemedi: observation dizini temizlenemedi"),
    );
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
fn helper_missing_portal_screenshot_fails_closed_with_json() {
    use std::os::fd::AsRawFd;
    use std::os::unix::fs::PermissionsExt;
    use std::os::unix::io::FromRawFd;
    let helper = helper_module_path();
    let runtime = temp_root("helper-missing-screenshot");
    let mut permissions = fs::metadata(&runtime).unwrap().permissions();
    permissions.set_mode(0o700);
    fs::set_permissions(&runtime, permissions).unwrap();
    let name = std::ffi::CString::new("maraton-gui-helper-missing-screenshot").unwrap();
    let fd =
        unsafe { libc::memfd_create(name.as_ptr(), libc::MFD_CLOEXEC | libc::MFD_ALLOW_SEALING) };
    assert!(fd >= 0, "memfd oluşturulamadı");
    let fd_flags = unsafe { libc::fcntl(fd, libc::F_GETFD) };
    assert!(fd_flags >= 0);
    assert_eq!(
        unsafe { libc::fcntl(fd, libc::F_SETFD, fd_flags & !libc::FD_CLOEXEC) },
        0
    );
    let capture = unsafe { std::fs::File::from_raw_fd(fd) };
    let mut capture_permissions = capture.metadata().unwrap().permissions();
    capture_permissions.set_mode(0o600);
    capture.set_permissions(capture_permissions).unwrap();
    let output = Command::new("/usr/bin/dbus-run-session")
        .arg("--")
        .arg("/usr/bin/python3")
        .arg("-c")
        .arg(
            r#"
import importlib.util, sys
helper_path, fd_spec = sys.argv[1], sys.argv[2]
spec = importlib.util.spec_from_file_location("gui_observe", helper_path)
mod = importlib.util.module_from_spec(spec)
spec.loader.exec_module(mod)
mod.observe_windows = lambda: ("MARATON-XFCE-GTK", ["MARATON-XFCE-GTK"], ["dialog:MARATON-XFCE-GTK"])
sys.argv = ["gui_observe.py", "gui-aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa", fd_spec]
mod.main()
"#,
        )
        .arg(&helper)
        .arg(format!("/proc/self/fd/{}", capture.as_raw_fd()))
        .env("DISPLAY", ":99")
        .env_remove("WAYLAND_DISPLAY")
        .env("XDG_CURRENT_DESKTOP", "XFCE")
        .env("XDG_SESSION_DESKTOP", "xfce")
        .env("XDG_SESSION_TYPE", "x11")
        .env("XDG_RUNTIME_DIR", runtime.to_str().unwrap())
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        !output.status.success(),
        "Screenshot arayüzü yokken helper başarılı olmamalı: stdout={stdout} stderr={stderr}"
    );
    let parsed: serde_json::Value = serde_json::from_str(stdout.trim()).unwrap_or_else(|_| {
        panic!("helper JSON fail-closed üretmeli: stdout={stdout} stderr={stderr}")
    });
    assert_eq!(parsed.get("ok"), Some(&serde_json::Value::Bool(false)));
    let error = parsed
        .get("error")
        .and_then(|value| value.as_str())
        .unwrap_or("");
    assert!(
        error.contains("portal") || error.contains("screenshot") || error.contains("Screenshot"),
        "fail-closed hata portal/screenshot belirtmeli: {error}"
    );
}

#[test]
fn helper_writes_png_to_anonymous_memfd_capture() {
    use std::os::fd::AsRawFd;
    use std::os::unix::fs::{MetadataExt, PermissionsExt};
    use std::os::unix::io::FromRawFd;
    let helper = helper_module_path();
    let name = std::ffi::CString::new("maraton-gui-helper-memfd-test").unwrap();
    let fd =
        unsafe { libc::memfd_create(name.as_ptr(), libc::MFD_CLOEXEC | libc::MFD_ALLOW_SEALING) };
    assert!(fd >= 0, "memfd oluşturulamadı");
    let fd_flags = unsafe { libc::fcntl(fd, libc::F_GETFD) };
    assert!(fd_flags >= 0);
    assert_eq!(
        unsafe { libc::fcntl(fd, libc::F_SETFD, fd_flags & !libc::FD_CLOEXEC) },
        0
    );
    let capture = unsafe { std::fs::File::from_raw_fd(fd) };
    let mut permissions = capture.metadata().unwrap().permissions();
    permissions.set_mode(0o600);
    capture.set_permissions(permissions).unwrap();
    assert_eq!(
        capture.metadata().unwrap().nlink(),
        0,
        "Linux memfd nlink değeri 0 olmalıdır"
    );
    let output = Command::new("/usr/bin/python3")
        .arg("-c")
        .arg(
            r#"
import importlib.util, sys
helper_path, fd_spec, png_hex = sys.argv[1], sys.argv[2], sys.argv[3]
spec = importlib.util.spec_from_file_location("gui_observe", helper_path)
mod = importlib.util.module_from_spec(spec)
spec.loader.exec_module(mod)
mod.write_inherited_capture(fd_spec, bytes.fromhex(png_hex))
print("memfd-write-ok")
"#,
        )
        .arg(&helper)
        .arg(format!("/proc/self/fd/{}", capture.as_raw_fd()))
        .arg(
            TINY_PNG
                .iter()
                .map(|byte| format!("{byte:02x}"))
                .collect::<String>(),
        )
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        output.status.success() && stdout.contains("memfd-write-ok"),
        "helper anonim memfd capture yazamadı: stdout={stdout} stderr={stderr}"
    );
    use std::io::{Read, Seek, SeekFrom};
    let mut capture = capture;
    capture.seek(SeekFrom::Start(0)).unwrap();
    let mut written = Vec::new();
    capture.read_to_end(&mut written).unwrap();
    assert_eq!(
        written, TINY_PNG,
        "helper memfd capture içeriği yazılan PNG ile aynı olmalı"
    );
}

#[test]
fn helper_rejects_unlinked_regular_capture_with_zero_nlink() {
    use std::os::unix::fs::{MetadataExt, PermissionsExt};
    let root = temp_root("unlinked-helper-capture");
    let path = root.join("gone.png");
    fs::write(&path, b"").unwrap();
    let mut permissions = fs::metadata(&path).unwrap().permissions();
    permissions.set_mode(0o600);
    fs::set_permissions(&path, permissions).unwrap();
    let capture = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(&path)
        .unwrap();
    use std::os::fd::AsRawFd;
    let fd = capture.as_raw_fd();
    let fd_flags = unsafe { libc::fcntl(fd, libc::F_GETFD) };
    assert!(fd_flags >= 0);
    assert_eq!(
        unsafe { libc::fcntl(fd, libc::F_SETFD, fd_flags & !libc::FD_CLOEXEC) },
        0
    );
    fs::remove_file(&path).unwrap();
    assert_eq!(
        capture.metadata().unwrap().nlink(),
        0,
        "silinmiş regular file nlink değeri 0 olmalıdır"
    );
    let output = Command::new("/usr/bin/python3")
        .arg("-c")
        .arg(
            r#"
import importlib.util, sys
helper_path, fd_spec, png_hex = sys.argv[1], sys.argv[2], sys.argv[3]
spec = importlib.util.spec_from_file_location("gui_observe", helper_path)
mod = importlib.util.module_from_spec(spec)
spec.loader.exec_module(mod)
mod.write_inherited_capture(fd_spec, bytes.fromhex(png_hex))
print("unlinked-write-ok")
"#,
        )
        .arg(helper_module_path())
        .arg(format!("/proc/self/fd/{fd}"))
        .arg(
            TINY_PNG
                .iter()
                .map(|byte| format!("{byte:02x}"))
                .collect::<String>(),
        )
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        !output.status.success() && stdout.contains("capture düzenli tek bağlantılı dosya değil"),
        "unlinked regular capture kabul edilmemeli: stdout={stdout} stderr={stderr}"
    );
}

fn inheritable_memfd(label: &str, sealable: bool) -> std::fs::File {
    use std::os::fd::AsRawFd;
    use std::os::unix::fs::PermissionsExt;
    use std::os::unix::io::FromRawFd;
    let name = std::ffi::CString::new(label).unwrap();
    let mut flags = libc::MFD_CLOEXEC;
    if sealable {
        flags |= libc::MFD_ALLOW_SEALING;
    }
    let fd = unsafe { libc::memfd_create(name.as_ptr(), flags) };
    assert!(fd >= 0, "memfd oluşturulamadı");
    let fd_flags = unsafe { libc::fcntl(fd, libc::F_GETFD) };
    assert_eq!(
        unsafe { libc::fcntl(fd, libc::F_SETFD, fd_flags & !libc::FD_CLOEXEC) },
        0
    );
    let capture = unsafe { std::fs::File::from_raw_fd(fd) };
    let mut permissions = capture.metadata().unwrap().permissions();
    permissions.set_mode(0o600);
    capture.set_permissions(permissions).unwrap();
    let _ = capture.as_raw_fd();
    capture
}

fn run_helper_write(capture: &std::fs::File, png: &[u8]) -> std::process::Output {
    use std::os::fd::AsRawFd;
    Command::new("/usr/bin/python3")
        .arg("-c")
        .arg(
            r#"
import importlib.util, sys
helper_path, fd_spec, png_hex = sys.argv[1], sys.argv[2], sys.argv[3]
spec = importlib.util.spec_from_file_location("gui_observe", helper_path)
mod = importlib.util.module_from_spec(spec)
spec.loader.exec_module(mod)
mod.write_inherited_capture(fd_spec, bytes.fromhex(png_hex))
print("helper-write-ok")
"#,
        )
        .arg(helper_module_path())
        .arg(format!("/proc/self/fd/{}", capture.as_raw_fd()))
        .arg(
            png.iter()
                .map(|byte| format!("{byte:02x}"))
                .collect::<String>(),
        )
        .output()
        .unwrap()
}

#[test]
fn helper_write_then_parent_seals_memfd() {
    use std::io::{Read, Seek, SeekFrom};
    use std::os::fd::AsRawFd;
    let capture = inheritable_memfd("maraton-gui-helper-seal", true);
    let output = run_helper_write(&capture, TINY_PNG);
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        output.status.success() && stdout.contains("helper-write-ok"),
        "helper mühürlenebilir memfd'ye yazamadı: stdout={stdout} stderr={stderr}"
    );
    let required = libc::F_SEAL_WRITE | libc::F_SEAL_GROW | libc::F_SEAL_SHRINK | libc::F_SEAL_SEAL;
    for seal in [
        libc::F_SEAL_WRITE,
        libc::F_SEAL_GROW,
        libc::F_SEAL_SHRINK,
        libc::F_SEAL_SEAL,
    ] {
        assert_eq!(
            unsafe { libc::fcntl(capture.as_raw_fd(), libc::F_ADD_SEALS, seal) },
            0,
            "helper sonrası seal uygulanabilmeli"
        );
    }
    let seals = unsafe { libc::fcntl(capture.as_raw_fd(), libc::F_GET_SEALS) };
    assert_eq!(seals & required, required);
    let mut capture = capture;
    capture.seek(SeekFrom::Start(0)).unwrap();
    let mut written = Vec::new();
    capture.read_to_end(&mut written).unwrap();
    assert_eq!(written, TINY_PNG);
    capture.seek(SeekFrom::Start(0)).unwrap();
    use std::io::Write;
    assert!(capture.write_all(b"nope").is_err());
}

#[test]
fn helper_rejects_already_sealed_memfd() {
    use std::os::fd::AsRawFd;
    let capture = inheritable_memfd("maraton-gui-helper-presealed", true);
    let required = libc::F_SEAL_WRITE | libc::F_SEAL_GROW | libc::F_SEAL_SHRINK | libc::F_SEAL_SEAL;
    assert_eq!(
        unsafe { libc::fcntl(capture.as_raw_fd(), libc::F_ADD_SEALS, required) },
        0
    );
    let output = run_helper_write(&capture, TINY_PNG);
    assert!(
        !output.status.success(),
        "önceden mühürlü memfd'ye helper yazamamalı"
    );
}

#[test]
fn helper_rejects_closed_capture_descriptor() {
    let output = Command::new("/usr/bin/python3")
        .arg("-c")
        .arg(
            r#"
import importlib.util, sys
helper_path = sys.argv[1]
spec = importlib.util.spec_from_file_location("gui_observe", helper_path)
mod = importlib.util.module_from_spec(spec)
spec.loader.exec_module(mod)
mod.write_inherited_capture("/proc/self/fd/999999", b"\x89PNG\r\n\x1a\n")
print("closed-write-ok")
"#,
        )
        .arg(helper_module_path())
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        !output.status.success() && !stdout.contains("closed-write-ok"),
        "kapatılmış descriptor reddedilmeli: stdout={stdout}"
    );
}

fn run_lock_helper(env: &[(&str, &str)], body: &str) -> std::process::Output {
    let mut command = Command::new("/usr/bin/python3");
    command.arg("-c").arg(body).arg(helper_module_path());
    for (key, value) in env {
        command.env(key, value);
    }
    command.output().unwrap()
}

#[test]
fn portal_lock_rejects_symlink() {
    use std::os::unix::fs::symlink;
    let runtime = temp_root("lock-symlink");
    use std::os::unix::fs::PermissionsExt;
    let mut permissions = fs::metadata(&runtime).unwrap().permissions();
    permissions.set_mode(0o700);
    fs::set_permissions(&runtime, permissions).unwrap();
    let target = runtime.join("real.lock");
    fs::write(&target, b"").unwrap();
    let link = runtime.join(format!("maraton-gui-portal-{}.lock", libc_uid()));
    symlink(&target, &link).unwrap();
    let output = run_lock_helper(
        &[("XDG_RUNTIME_DIR", runtime.to_str().unwrap())],
        r#"
import importlib.util, sys
spec = importlib.util.spec_from_file_location("gui_observe", sys.argv[1])
mod = importlib.util.module_from_spec(spec)
spec.loader.exec_module(mod)
fd = mod.acquire_portal_screenshot_lock()
print("lock-ok", fd)
"#,
    );
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        !output.status.success() && !stdout.contains("lock-ok"),
        "symlink lock reddedilmeli: stdout={stdout} stderr={}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn portal_lock_rejects_wrong_mode() {
    use std::os::unix::fs::PermissionsExt;
    let runtime = temp_root("lock-mode");
    let mut permissions = fs::metadata(&runtime).unwrap().permissions();
    permissions.set_mode(0o700);
    fs::set_permissions(&runtime, permissions).unwrap();
    let path = runtime.join(format!("maraton-gui-portal-{}.lock", libc_uid()));
    fs::write(&path, b"").unwrap();
    let mut permissions = fs::metadata(&path).unwrap().permissions();
    permissions.set_mode(0o644);
    fs::set_permissions(&path, permissions).unwrap();
    let output = run_lock_helper(
        &[("XDG_RUNTIME_DIR", runtime.to_str().unwrap())],
        r#"
import importlib.util, sys
spec = importlib.util.spec_from_file_location("gui_observe", sys.argv[1])
mod = importlib.util.module_from_spec(spec)
spec.loader.exec_module(mod)
fd = mod.acquire_portal_screenshot_lock()
print("lock-ok", fd)
"#,
    );
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        !output.status.success() && !stdout.contains("lock-ok"),
        "bozuk izinli lock reddedilmeli: stdout={stdout}"
    );
}

#[test]
fn portal_lock_released_after_failed_holder() {
    let runtime = temp_root("lock-release");
    use std::os::unix::fs::PermissionsExt;
    let mut permissions = fs::metadata(&runtime).unwrap().permissions();
    permissions.set_mode(0o700);
    fs::set_permissions(&runtime, permissions).unwrap();
    let first = run_lock_helper(
        &[("XDG_RUNTIME_DIR", runtime.to_str().unwrap())],
        r#"
import importlib.util, sys
spec = importlib.util.spec_from_file_location("gui_observe", sys.argv[1])
mod = importlib.util.module_from_spec(spec)
spec.loader.exec_module(mod)
fd = mod.acquire_portal_screenshot_lock()
raise SystemExit(3)
"#,
    );
    assert!(!first.status.success());
    let second = run_lock_helper(
        &[("XDG_RUNTIME_DIR", runtime.to_str().unwrap())],
        r#"
import importlib.util, sys
spec = importlib.util.spec_from_file_location("gui_observe", sys.argv[1])
mod = importlib.util.module_from_spec(spec)
spec.loader.exec_module(mod)
fd = mod.acquire_portal_screenshot_lock()
print("lock-ok", fd)
"#,
    );
    let stdout = String::from_utf8_lossy(&second.stdout);
    assert!(
        second.status.success() && stdout.contains("lock-ok"),
        "önceki başarısız işlem kilidi bırakmalı: stdout={stdout} stderr={}",
        String::from_utf8_lossy(&second.stderr)
    );
}

#[test]
fn collect_gui_fails_closed_without_portal_broker_when_collector_configured() {
    let root = temp_root("fail-closed-no-broker");
    let mut allowed = std::collections::HashSet::new();
    allowed.insert(libc_uid());
    let mut engine = VerificationEngine::open_with_gui_observer(
        &root,
        Arc::new(FakeGuiObserver::ready(observation("Maraton"))),
    )
    .unwrap();
    engine.set_gui_collector_client(Some(maraton_verification::GuiCollectorClient::for_testing(
        root.join("missing-collector.sock"),
        Some(libc_uid()),
        false,
    )));
    let err = engine.collect_gui("task-no-broker").unwrap_err();
    assert!(
        matches!(err, maraton_verification::VerificationError::Security(_)),
        "broker yokken yerel helper fallback reddedilmeli: {err}"
    );
    assert!(
        !root.join("evidence").join("gui").exists(),
        "broker yokken yerel evidence/gui oluşmamalı"
    );
    let result = engine.verify(&VerificationRequest {
        task_id: "task-no-broker".into(),
        expected_result: "pencere".into(),
        actual_result: "model tamam dedi".into(),
        evidence_ids: vec![],
        rules: vec![VerificationRule::GuiState {
            expected_window: "Maraton".into(),
        }],
    });
    assert_ne!(result.status, VerificationStatus::Verified);
    assert!(!result.verified_success);
    let audits = engine.audit_records().unwrap();
    assert!(audits
        .iter()
        .any(|record| record.event == "evidence_rejected"));
    let _ = allowed;
}

#[test]
fn helper_rejects_unsealable_memfd_without_allow_sealing() {
    use std::os::unix::fs::PermissionsExt;
    use std::os::unix::io::FromRawFd;
    let name = std::ffi::CString::new("maraton-gui-unsealable").unwrap();
    let fd = unsafe { libc::memfd_create(name.as_ptr(), libc::MFD_CLOEXEC) };
    assert!(fd >= 0);
    let fd_flags = unsafe { libc::fcntl(fd, libc::F_GETFD) };
    assert_eq!(
        unsafe { libc::fcntl(fd, libc::F_SETFD, fd_flags & !libc::FD_CLOEXEC) },
        0
    );
    let capture = unsafe { std::fs::File::from_raw_fd(fd) };
    let mut permissions = capture.metadata().unwrap().permissions();
    permissions.set_mode(0o600);
    capture.set_permissions(permissions).unwrap();
    let output = run_helper_write(&capture, TINY_PNG);
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        !output.status.success() && stdout.contains("capture mühürlü veya yazılamaz"),
        "MFD_ALLOW_SEALING olmayan memfd yazılamamalı: stdout={stdout}"
    );
}

#[test]
fn helper_read_policy_requires_full_memfd_seals() {
    use std::os::fd::AsRawFd;
    let capture = inheritable_memfd("maraton-gui-read-seals", true);
    let output = run_helper_write(&capture, TINY_PNG);
    assert!(output.status.success());
    let unsealed = Command::new("/usr/bin/python3")
        .arg("-c")
        .arg(
            r#"
import importlib.util, os, sys
helper_path, fd_spec = sys.argv[1], sys.argv[2]
spec = importlib.util.spec_from_file_location("gui_observe", helper_path)
mod = importlib.util.module_from_spec(spec)
spec.loader.exec_module(mod)
fd = os.open(fd_spec, os.O_RDONLY)
meta = os.fstat(fd)
print("readable" if mod.capture_readable_after_seal(fd, meta) else "rejected")
"#,
        )
        .arg(helper_module_path())
        .arg(format!("/proc/self/fd/{}", capture.as_raw_fd()))
        .output()
        .unwrap();
    assert!(
        String::from_utf8_lossy(&unsealed.stdout).contains("rejected"),
        "mühürsüz memfd okuma politikası reddetmeli"
    );
    let required = libc::F_SEAL_WRITE | libc::F_SEAL_GROW | libc::F_SEAL_SHRINK | libc::F_SEAL_SEAL;
    assert_eq!(
        unsafe { libc::fcntl(capture.as_raw_fd(), libc::F_ADD_SEALS, required) },
        0
    );
    let sealed = Command::new("/usr/bin/python3")
        .arg("-c")
        .arg(
            r#"
import importlib.util, os, sys
helper_path, fd_spec = sys.argv[1], sys.argv[2]
spec = importlib.util.spec_from_file_location("gui_observe", helper_path)
mod = importlib.util.module_from_spec(spec)
spec.loader.exec_module(mod)
fd = os.open(fd_spec, os.O_RDONLY)
meta = os.fstat(fd)
print("readable" if mod.capture_readable_after_seal(fd, meta) else "rejected")
"#,
        )
        .arg(helper_module_path())
        .arg(format!("/proc/self/fd/{}", capture.as_raw_fd()))
        .output()
        .unwrap();
    assert!(
        String::from_utf8_lossy(&sealed.stdout).contains("readable"),
        "tam mühürlü memfd okuma politikası kabul etmeli: {}",
        String::from_utf8_lossy(&sealed.stdout)
    );
}

#[test]
fn portal_lock_serializes_two_waiters() {
    use std::os::unix::fs::PermissionsExt;
    let runtime = temp_root("lock-parallel");
    let mut permissions = fs::metadata(&runtime).unwrap().permissions();
    permissions.set_mode(0o700);
    fs::set_permissions(&runtime, permissions).unwrap();
    let first = Command::new("/usr/bin/python3")
        .arg("-c")
        .arg(
            r#"
import importlib.util, sys, time
spec = importlib.util.spec_from_file_location("gui_observe", sys.argv[1])
mod = importlib.util.module_from_spec(spec)
spec.loader.exec_module(mod)
fd = mod.acquire_portal_screenshot_lock()
print("held", flush=True)
time.sleep(1.0)
print("released", flush=True)
"#,
        )
        .arg(helper_module_path())
        .env("XDG_RUNTIME_DIR", runtime.to_str().unwrap())
        .stdout(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    std::thread::sleep(std::time::Duration::from_millis(200));
    let second = run_lock_helper(
        &[("XDG_RUNTIME_DIR", runtime.to_str().unwrap())],
        r#"
import importlib.util, sys
spec = importlib.util.spec_from_file_location("gui_observe", sys.argv[1])
mod = importlib.util.module_from_spec(spec)
spec.loader.exec_module(mod)
fd = mod.acquire_portal_screenshot_lock()
print("lock-ok", fd)
"#,
    );
    let first_out = first.wait_with_output().unwrap();
    let first_stdout = String::from_utf8_lossy(&first_out.stdout);
    let second_stdout = String::from_utf8_lossy(&second.stdout);
    assert!(first_stdout.contains("held") && first_stdout.contains("released"));
    assert!(
        second.status.success() && second_stdout.contains("lock-ok"),
        "ikinci kilit bekleyip alınmalı: {second_stdout}"
    );
}
