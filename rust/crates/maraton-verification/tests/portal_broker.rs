use maraton_verification::{
    ensure_private_storage_dir, handle_broker_connection, handle_client_connection, sha256_hex,
    CollectorServerConfig, FakeGuiObserver, GuiCollectorClient, GuiObservation,
    GuiPortalBrokerClient, PortalBrokerConfig, VerificationEngine, VerificationError,
    VerificationRequest, VerificationRule, VerificationStatus,
};
use std::collections::HashSet;
use std::fs;
use std::os::unix::net::UnixListener;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread;
use std::time::Duration;

const TINY_PNG: &[u8] = &[
    0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x48, 0x44, 0x52,
    0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1F, 0x15, 0xC4,
    0x89, 0x00, 0x00, 0x00, 0x0A, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9C, 0x63, 0x00, 0x01, 0x00, 0x00,
    0x05, 0x00, 0x01, 0x0D, 0x0A, 0x2D, 0xB4, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45, 0x4E, 0x44, 0xAE,
    0x42, 0x60, 0x82,
];

fn temp_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "maraton-broker-{name}-{}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn my_uid() -> u32 {
    unsafe { libc::geteuid() }
}

fn fake_observation(window: &str) -> GuiObservation {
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

struct BrokerServer {
    socket_path: PathBuf,
    stop: Arc<AtomicBool>,
    handle: Option<thread::JoinHandle<()>>,
}

impl BrokerServer {
    fn start(name: &str, allowed_uids: HashSet<u32>, window: &'static str) -> Self {
        let base = temp_dir(name);
        let socket_path = base.join("broker.sock");
        let listener = UnixListener::bind(&socket_path).unwrap();
        listener.set_nonblocking(true).unwrap();
        let stop = Arc::new(AtomicBool::new(false));
        let stop_clone = stop.clone();
        let config = PortalBrokerConfig {
            socket_path: socket_path.clone(),
            allowed_client_uids: allowed_uids,
            socket_mode: 0o600,
        };
        let handle = thread::spawn(move || {
            while !stop_clone.load(Ordering::Relaxed) {
                match listener.accept() {
                    Ok((stream, _)) => {
                        let _ = stream.set_nonblocking(false);
                        let _ = handle_broker_connection(stream, &config, |_obs_id| {
                            Ok(fake_observation(window))
                        });
                    }
                    Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => {
                        thread::sleep(Duration::from_millis(5));
                    }
                    Err(_) => break,
                }
            }
        });
        Self {
            socket_path,
            stop,
            handle: Some(handle),
        }
    }
}

impl Drop for BrokerServer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
        let _ = fs::remove_file(&self.socket_path);
    }
}

struct CollectorServer {
    socket_path: PathBuf,
    stop: Arc<AtomicBool>,
    handle: Option<thread::JoinHandle<()>>,
}

impl CollectorServer {
    fn start(name: &str, allowed_uids: HashSet<u32>) -> Self {
        let base = temp_dir(name);
        let socket_path = base.join("collector.sock");
        let storage_dir = base.join("storage");
        ensure_private_storage_dir(&storage_dir).unwrap();
        let listener = UnixListener::bind(&socket_path).unwrap();
        listener.set_nonblocking(true).unwrap();
        let stop = Arc::new(AtomicBool::new(false));
        let stop_clone = stop.clone();
        let config = CollectorServerConfig {
            socket_path: socket_path.clone(),
            storage_dir,
            allowed_client_uids: allowed_uids,
            socket_mode: 0o600,
        };
        let handle = thread::spawn(move || {
            while !stop_clone.load(Ordering::Relaxed) {
                match listener.accept() {
                    Ok((stream, _)) => {
                        let _ = stream.set_nonblocking(false);
                        let _ = handle_client_connection(stream, &config);
                    }
                    Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => {
                        thread::sleep(Duration::from_millis(5));
                    }
                    Err(_) => break,
                }
            }
        });
        Self {
            socket_path,
            stop,
            handle: Some(handle),
        }
    }
}

impl Drop for CollectorServer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
        let _ = fs::remove_file(&self.socket_path);
    }
}

#[test]
fn portal_broker_rejects_unauthorized_client_uid() {
    let mut allowed = HashSet::new();
    allowed.insert(my_uid().saturating_add(1));
    let server = BrokerServer::start("unauth", allowed, "Maraton");
    let client = GuiPortalBrokerClient::new(server.socket_path.clone(), None);
    let err = client.health().unwrap_err();
    assert!(matches!(err, VerificationError::Security(_)));
}

#[test]
fn portal_broker_captures_observation_and_validates_id() {
    let mut allowed = HashSet::new();
    allowed.insert(my_uid());
    let server = BrokerServer::start("capture", allowed, "Broker Window");
    let client = GuiPortalBrokerClient::new(server.socket_path.clone(), Some(my_uid()));

    let health = client.health().unwrap();
    assert_eq!(health.broker_uid, my_uid());

    let bad = client.capture_observation("../evil");
    assert!(matches!(bad, Err(VerificationError::Security(_))));

    let obs = client
        .capture_observation("gui-aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa")
        .unwrap();
    assert_eq!(obs.focused_window, "Broker Window");
    assert_eq!(obs.screenshot_png, TINY_PNG);
}

#[test]
fn engine_uses_portal_broker_and_collector_with_zero_local_workspace() {
    let mut allowed = HashSet::new();
    allowed.insert(my_uid());
    let broker = BrokerServer::start("e2e-broker", allowed.clone(), "Isolated Window");
    let collector = CollectorServer::start("e2e-collector", allowed);
    let root = temp_dir("e2e-root");

    let mut engine = VerificationEngine::open_with_gui_observer(
        &root,
        Arc::new(FakeGuiObserver::ready(fake_observation("Unused Local"))),
    )
    .unwrap();
    engine.set_gui_portal_broker_client(Some(GuiPortalBrokerClient::new(
        broker.socket_path.clone(),
        Some(my_uid()),
    )));
    engine.set_gui_collector_client(Some(GuiCollectorClient::for_testing(
        collector.socket_path.clone(),
        Some(my_uid()),
        false,
    )));

    let evidence = engine.collect_gui("task-broker-e2e").unwrap();
    assert!(evidence
        .content_ref
        .as_deref()
        .unwrap()
        .starts_with("collector://gui/"));
    assert!(
        !root.join("evidence").join("gui").exists(),
        "portal broker + remote collector akışında yerel evidence/gui dizini oluşturulmamalı"
    );

    let verified = engine.verify(&VerificationRequest {
        task_id: "task-broker-e2e".into(),
        expected_result: "pencere".into(),
        actual_result: "model tamam dedi".into(),
        evidence_ids: vec![evidence.evidence_id],
        rules: vec![VerificationRule::GuiState {
            expected_window: "Isolated Window".into(),
        }],
    });
    assert_eq!(verified.status, VerificationStatus::Verified);
    assert!(verified.verified_success);
}
