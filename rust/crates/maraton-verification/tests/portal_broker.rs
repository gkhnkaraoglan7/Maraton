use maraton_verification::{
    ensure_private_storage_dir, handle_broker_connection, handle_client_connection, sha256_hex,
    BrokerRequest, BrokerResponse, CollectorServerConfig, FakeGuiObserver, GuiCollectorClient,
    GuiObservation, GuiObserver, GuiPortalBrokerClient, PortalBrokerConfig, VerificationEngine,
    VerificationError, VerificationRequest, VerificationRule, VerificationStatus,
    GUI_PORTAL_BROKER_PROTOCOL_VERSION,
};
use std::collections::HashSet;
use std::fs;
use std::io::{Read, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread;
use std::time::{Duration, Instant};

/// Core process has no local GUI session variables; live_available is always false.
struct UnavailableCoreGuiObserver;

impl GuiObserver for UnavailableCoreGuiObserver {
    fn live_available(&self) -> bool {
        false
    }

    fn session_binding(&self) -> String {
        sha256_hex(b"core-process-has-no-gui-session")
    }

    fn observe(
        &self,
        _screenshot_dir: &Path,
        _observation_id: &str,
    ) -> Result<GuiObservation, VerificationError> {
        Err(VerificationError::NotImplemented)
    }
}

static ENV_LOCK: Mutex<()> = Mutex::new(());

fn production_broker_config(
    collector: &CollectorServer,
    broker: &ScriptedBrokerServer,
) -> maraton_verification::GuiRuntimeConfig {
    maraton_verification::GuiRuntimeConfig {
        collector_socket: Some(collector.socket_path.clone()),
        collector_uid: Some(my_uid().saturating_add(1)),
        broker_socket: Some(broker.socket_path.clone()),
        broker_uid: Some(my_uid()),
        observation_timeout_ms: 20_000,
        screenshot_byte_limit: 16 * 1024 * 1024,
    }
}

fn attach_live_test_clients(
    engine: &mut VerificationEngine,
    collector: &CollectorServer,
    broker: &ScriptedBrokerServer,
) {
    engine.set_gui_portal_broker_client(Some(GuiPortalBrokerClient::new(
        broker.socket_path.clone(),
        Some(my_uid()),
    )));
    engine.set_gui_collector_client(Some(GuiCollectorClient::for_testing(
        collector.socket_path.clone(),
        Some(my_uid()),
        false,
    )));
}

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

fn fake_observation(window: &str, session: &str) -> GuiObservation {
    GuiObservation {
        session_id_hash: session.to_string(),
        collected_at: maraton_verification::now_rfc3339(),
        focused_window: window.into(),
        windows: vec![window.into(), "Other".into()],
        ui_elements: vec!["button:Save".into()],
        screenshot_png: TINY_PNG.to_vec(),
        observation_ok: true,
        failure_reason: None,
    }
}

fn read_broker_error_frame(stream: &mut UnixStream) -> BrokerResponse {
    let mut len_buf = [0u8; 4];
    stream.read_exact(&mut len_buf).unwrap();
    let len = u32::from_be_bytes(len_buf) as usize;
    let mut header = vec![0u8; len];
    stream.read_exact(&mut header).unwrap();
    let mut plen_buf = [0u8; 4];
    stream.read_exact(&mut plen_buf).unwrap();
    let plen = u32::from_be_bytes(plen_buf) as usize;
    if plen > 0 {
        let mut payload = vec![0u8; plen];
        stream.read_exact(&mut payload).unwrap();
    }
    serde_json::from_slice(&header).unwrap()
}

fn read_broker_request(stream: &mut UnixStream) -> BrokerRequest {
    let mut len_buf = [0u8; 4];
    stream.read_exact(&mut len_buf).unwrap();
    let len = u32::from_be_bytes(len_buf) as usize;
    let mut header = vec![0u8; len];
    stream.read_exact(&mut header).unwrap();
    let mut plen_buf = [0u8; 4];
    stream.read_exact(&mut plen_buf).unwrap();
    let plen = u32::from_be_bytes(plen_buf) as usize;
    if plen > 0 {
        let mut p = vec![0u8; plen];
        stream.read_exact(&mut p).unwrap();
    }
    serde_json::from_slice(&header).unwrap()
}

fn write_broker_response(stream: &mut UnixStream, resp: &BrokerResponse, payload: &[u8]) {
    let header = serde_json::to_vec(resp).unwrap();
    stream
        .write_all(&(header.len() as u32).to_be_bytes())
        .unwrap();
    stream.write_all(&header).unwrap();
    stream
        .write_all(&(payload.len() as u32).to_be_bytes())
        .unwrap();
    if !payload.is_empty() {
        stream.write_all(payload).unwrap();
    }
    stream.flush().unwrap();
}

struct BrokerServer {
    socket_path: PathBuf,
    stop: Arc<AtomicBool>,
    accepted: Arc<(Mutex<u64>, Condvar)>,
    handled: Arc<(Mutex<u64>, Condvar)>,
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
        let accepted = Arc::new((Mutex::new(0), Condvar::new()));
        let handled = Arc::new((Mutex::new(0), Condvar::new()));
        let accepted_clone = Arc::clone(&accepted);
        let handled_clone = Arc::clone(&handled);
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
                        {
                            let (lock, cv) = &*accepted_clone;
                            let mut count = lock.lock().unwrap_or_else(|err| err.into_inner());
                            *count += 1;
                            cv.notify_all();
                        }
                        let _ = handle_broker_connection(stream, &config, |_obs_id| {
                            Ok(fake_observation(window, &sha256_hex(b"test-session")))
                        });
                        {
                            let (lock, cv) = &*handled_clone;
                            let mut count = lock.lock().unwrap_or_else(|err| err.into_inner());
                            *count += 1;
                            cv.notify_all();
                        }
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
            accepted,
            handled,
            handle: Some(handle),
        }
    }

    fn wait_for_count(pair: &(Mutex<u64>, Condvar), expected: u64) {
        let (lock, cv) = pair;
        let mut count = lock.lock().unwrap_or_else(|err| err.into_inner());
        while *count < expected {
            count = cv.wait(count).unwrap_or_else(|err| err.into_inner());
        }
    }

    fn wait_for_accepted(&self, expected: u64) {
        Self::wait_for_count(&self.accepted, expected);
    }

    fn wait_for_handled(&self, expected: u64) {
        Self::wait_for_count(&self.handled, expected);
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

struct ScriptedBrokerServer {
    socket_path: PathBuf,
    health_session: Arc<Mutex<String>>,
    capture_session: Arc<Mutex<String>>,
    session_available: Arc<AtomicBool>,
    stop: Arc<AtomicBool>,
    handle: Option<thread::JoinHandle<()>>,
}

impl ScriptedBrokerServer {
    fn start(name: &str, health_session: String, capture_session: String) -> Self {
        let base = temp_dir(name);
        let socket_path = base.join("broker.sock");
        let listener = UnixListener::bind(&socket_path).unwrap();
        listener.set_nonblocking(true).unwrap();
        let stop = Arc::new(AtomicBool::new(false));
        let stop_clone = stop.clone();
        let h_sess = Arc::new(Mutex::new(health_session));
        let c_sess = Arc::new(Mutex::new(capture_session));
        let avail = Arc::new(AtomicBool::new(true));
        let h_clone = Arc::clone(&h_sess);
        let c_clone = Arc::clone(&c_sess);
        let a_clone = Arc::clone(&avail);
        let uid = my_uid();

        let handle = thread::spawn(move || {
            while !stop_clone.load(Ordering::Relaxed) {
                match listener.accept() {
                    Ok((mut stream, _)) => {
                        let _ = stream.set_nonblocking(false);
                        let req = read_broker_request(&mut stream);
                        match req {
                            BrokerRequest::Health => {
                                let resp = BrokerResponse::Health {
                                    protocol_version: GUI_PORTAL_BROKER_PROTOCOL_VERSION,
                                    broker_uid: uid,
                                    session_available: a_clone.load(Ordering::Relaxed),
                                    session_id_hash: h_clone.lock().unwrap().clone(),
                                };
                                write_broker_response(&mut stream, &resp, &[]);
                            }
                            BrokerRequest::CaptureObservation { observation_id } => {
                                let session = c_clone.lock().unwrap().clone();
                                let resp = BrokerResponse::Observation {
                                    observation_id,
                                    session_id_hash: session,
                                    collected_at: maraton_verification::now_rfc3339(),
                                    focused_window: "Broker Session Window".into(),
                                    windows: vec!["Broker Session Window".into()],
                                    ui_elements: vec!["button:OK".into()],
                                    screenshot_sha256: sha256_hex(TINY_PNG),
                                    broker_uid: uid,
                                };
                                write_broker_response(&mut stream, &resp, TINY_PNG);
                            }
                        }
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
            health_session: h_sess,
            capture_session: c_sess,
            session_available: avail,
            stop,
            handle: Some(handle),
        }
    }
}

impl Drop for ScriptedBrokerServer {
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

    let mut stream = UnixStream::connect(&server.socket_path).unwrap();
    server.wait_for_accepted(1);
    let response = read_broker_error_frame(&mut stream);
    match response {
        BrokerResponse::Error { code, message } => {
            assert_eq!(code, "security");
            assert!(
                message.contains("yetkisiz"),
                "yetkisiz UID reddi Security mesajı taşımalı: {message}"
            );
        }
        other => panic!("yetkisiz UID bağlantısı Security çerçevesi almalı: {other:?}"),
    }
    server.wait_for_handled(1);
    let mut trailing = [0u8; 1];
    let closed = stream.read(&mut trailing).unwrap();
    assert_eq!(
        closed, 0,
        "yetkisiz UID bağlantısı Security yanıtından sonra kapanmalı"
    );
    drop(stream);

    let client = GuiPortalBrokerClient::new(server.socket_path.clone(), None);
    let err = client.health().unwrap_err();
    assert!(
        matches!(err, VerificationError::Security(_)),
        "üretim broker istemcisi yetkisiz UID için Security dönmeli: {err}"
    );
    server.wait_for_accepted(2);
    server.wait_for_handled(2);
}

#[test]
fn portal_broker_unauthorized_uid_returns_security_when_client_write_is_delayed() {
    let mut allowed = HashSet::new();
    allowed.insert(my_uid().saturating_add(1));
    let server = BrokerServer::start("unauth-delay", allowed, "Maraton");
    let client = GuiPortalBrokerClient::new(server.socket_path.clone(), None);

    for round in 0..16 {
        let mut stream = UnixStream::connect(&server.socket_path).unwrap();
        thread::sleep(Duration::from_millis(25));
        stream
            .set_read_timeout(Some(Duration::from_secs(2)))
            .unwrap();
        stream
            .set_write_timeout(Some(Duration::from_secs(2)))
            .unwrap();
        let write_result = (|| {
            let header = br#"{"op":"health"}"#;
            stream.write_all(&(header.len() as u32).to_be_bytes())?;
            stream.write_all(header)?;
            stream.write_all(&0u32.to_be_bytes())?;
            stream.flush()
        })();
        assert!(
            write_result.is_ok(),
            "gecikmeli yetkisiz yazma bağlantı kapanışıyla düşmemeli (tur {round}): {write_result:?}"
        );
        let mut len_buf = [0u8; 4];
        stream.read_exact(&mut len_buf).unwrap();
        let len = u32::from_be_bytes(len_buf) as usize;
        let mut header = vec![0u8; len];
        stream.read_exact(&mut header).unwrap();
        let mut plen_buf = [0u8; 4];
        stream.read_exact(&mut plen_buf).unwrap();
        let body = String::from_utf8(header).unwrap();
        assert!(
            body.contains("\"code\":\"security\""),
            "gecikmeli yetkisiz istemci Security çerçevesi almalı (tur {round}): {body}"
        );
        drop(stream);
        let err = client.health().unwrap_err();
        assert!(
            matches!(err, VerificationError::Security(_)),
            "üretim istemcisi gecikmeli turdan sonra da Security dönmeli: {err}"
        );
    }
}

#[test]
fn portal_broker_held_unauthorized_connection_does_not_block_next_client() {
    let mut allowed = HashSet::new();
    allowed.insert(my_uid().saturating_add(1));
    let server = BrokerServer::start("unauth-hold", allowed, "Maraton");
    let client = GuiPortalBrokerClient::new(server.socket_path.clone(), None);

    let held = UnixStream::connect(&server.socket_path).unwrap();
    thread::sleep(Duration::from_millis(25));
    let started = Instant::now();
    let err = client.health().unwrap_err();
    let elapsed = started.elapsed();
    drop(held);
    assert!(
        matches!(err, VerificationError::Security(_)),
        "tutulan yetkisiz broker bağlantısı sonraki istemciye Security dönmeli: {err}"
    );
    assert!(
        elapsed < Duration::from_millis(800),
        "tutulan yetkisiz broker bağlantısı sonraki istemciyi drain süresince bekletmemeli: {elapsed:?}"
    );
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
fn engine_uses_broker_session_hash_even_when_core_env_differs() {
    let mut allowed = HashSet::new();
    allowed.insert(my_uid());
    let broker_session = sha256_hex(b"systemd-user-broker-session");
    let core_session = sha256_hex(b"different-core-process-env");
    let broker = ScriptedBrokerServer::start(
        "session-diff-env",
        broker_session.clone(),
        broker_session.clone(),
    );
    let collector = CollectorServer::start("e2e-collector", allowed);
    let root = temp_dir("e2e-root");

    let mut engine = VerificationEngine::open_with_gui_observer(
        &root,
        Arc::new(
            FakeGuiObserver::ready(fake_observation("Unused Local", &core_session))
                .with_session(core_session),
        ),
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
    assert_eq!(
        evidence
            .metadata
            .get("session_id_hash")
            .and_then(|v| v.as_str()),
        Some(broker_session.as_str()),
        "kanıt Core env yerine broker health session_id_hash ile bağlanmalı"
    );
    assert!(
        !root.join("evidence").join("gui").exists(),
        "portal broker + remote collector akışında yerel evidence/gui dizini oluşturulmamalı"
    );

    let verified = engine.verify(&VerificationRequest {
        task_id: "task-broker-e2e".into(),
        expected_result: "pencere".into(),
        actual_result: "model tamam dedi".into(),
        evidence_ids: vec![evidence.evidence_id.clone()],
        rules: vec![VerificationRule::GuiState {
            expected_window: "Broker Session Window".into(),
        }],
    });
    assert_eq!(verified.status, VerificationStatus::Verified);
    assert!(verified.verified_success);

    // Changing the broker session after collect must invalidate verification.
    *broker.health_session.lock().unwrap() = sha256_hex(b"rotated-broker-session");
    let after_change = engine.verify(&VerificationRequest {
        task_id: "task-broker-e2e".into(),
        expected_result: "pencere".into(),
        actual_result: "model tamam dedi".into(),
        evidence_ids: vec![evidence.evidence_id],
        rules: vec![VerificationRule::GuiState {
            expected_window: "Broker Session Window".into(),
        }],
    });
    assert_eq!(after_change.status, VerificationStatus::Failed);
    assert!(!after_change.verified_success);
}

#[test]
fn broker_session_change_between_health_and_capture_is_rejected() {
    let mut allowed = HashSet::new();
    allowed.insert(my_uid());
    let broker = ScriptedBrokerServer::start(
        "session-race",
        sha256_hex(b"session-a"),
        sha256_hex(b"session-b"),
    );
    let collector = CollectorServer::start("race-collector", allowed);
    let root = temp_dir("race-root");

    let mut engine = VerificationEngine::open_with_gui_observer(
        &root,
        Arc::new(
            FakeGuiObserver::ready(fake_observation("Unused", &sha256_hex(b"session-b")))
                .with_session(sha256_hex(b"session-b")),
        ),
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

    let err = engine.collect_gui("task-session-race").unwrap_err();
    assert!(
        matches!(err, VerificationError::Rejected(_)),
        "health ile capture arasında oturum değişince reddedilmeli: {err}"
    );
    let result = engine.verify(&VerificationRequest {
        task_id: "task-session-race".into(),
        expected_result: "pencere".into(),
        actual_result: "model tamam dedi".into(),
        evidence_ids: vec![],
        rules: vec![VerificationRule::GuiState {
            expected_window: "Broker Session Window".into(),
        }],
    });
    assert_ne!(result.status, VerificationStatus::Verified);
    assert!(!result.verified_success);
}

#[test]
fn broker_invalid_or_unavailable_session_is_rejected() {
    let mut allowed = HashSet::new();
    allowed.insert(my_uid());
    let broker = ScriptedBrokerServer::start(
        "invalid-session",
        "not-a-sha256".into(),
        sha256_hex(b"session-a"),
    );
    let collector = CollectorServer::start("invalid-collector", allowed);
    let root = temp_dir("invalid-root");

    let mut engine = VerificationEngine::open_with_gui_observer(
        &root,
        Arc::new(FakeGuiObserver::ready(fake_observation(
            "Unused",
            &sha256_hex(b"session-a"),
        ))),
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

    let err = engine.collect_gui("task-bad-health").unwrap_err();
    assert!(matches!(err, VerificationError::Rejected(_)));

    // Restore valid session hash, mark session unavailable.
    *broker.health_session.lock().unwrap() = sha256_hex(b"session-a");
    broker.session_available.store(false, Ordering::Relaxed);
    *broker.capture_session.lock().unwrap() = sha256_hex(b"session-a");
    // In production mode, session_available=false must fail closed (and collector != broker UID).
    let cfg = maraton_verification::GuiRuntimeConfig {
        collector_socket: Some(collector.socket_path.clone()),
        collector_uid: Some(my_uid().saturating_add(1)),
        broker_socket: Some(broker.socket_path.clone()),
        broker_uid: Some(my_uid()),
        observation_timeout_ms: 20_000,
        screenshot_byte_limit: 16 * 1024 * 1024,
    };
    engine.apply_gui_runtime_config(&cfg).unwrap();
    let err = engine.collect_gui("task-no-session").unwrap_err();
    assert!(matches!(
        err,
        VerificationError::NotImplemented | VerificationError::Security(_)
    ));
}

#[test]
fn broker_backed_collect_succeeds_when_core_observer_is_unavailable() {
    let mut allowed = HashSet::new();
    allowed.insert(my_uid());
    let session = sha256_hex(b"broker-session-core-unavailable");
    let broker = ScriptedBrokerServer::start("core-unavail", session.clone(), session.clone());
    let collector = CollectorServer::start("core-unavail-collector", allowed);
    let root = temp_dir("core-unavail-root");

    let mut engine =
        VerificationEngine::open_with_gui_observer(&root, Arc::new(UnavailableCoreGuiObserver))
            .unwrap();
    assert!(!UnavailableCoreGuiObserver.live_available());
    engine
        .apply_gui_runtime_config(&production_broker_config(&collector, &broker))
        .unwrap();
    attach_live_test_clients(&mut engine, &collector, &broker);

    let evidence = engine
        .collect_gui("task-core-unavail")
        .expect("Core live_available=false iken broker health başarılıysa collect_gui çalışmalı");
    assert_eq!(
        evidence
            .metadata
            .get("session_id_hash")
            .and_then(|v| v.as_str()),
        Some(session.as_str())
    );

    let verified = engine.verify(&VerificationRequest {
        task_id: "task-core-unavail".into(),
        expected_result: "pencere".into(),
        actual_result: "model tamam dedi".into(),
        evidence_ids: vec![evidence.evidence_id.clone()],
        rules: vec![VerificationRule::GuiState {
            expected_window: "Broker Session Window".into(),
        }],
    });
    assert_eq!(
        verified.status,
        VerificationStatus::Verified,
        "evaluate_gui_rule Core observer GUI ortamına bağlı kalmamalı: {}",
        verified.reason
    );
    assert!(verified.verified_success);
}

#[test]
fn core_without_gui_env_accepts_matching_broker_session_hash() {
    let _guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let saved_wayland = std::env::var_os("WAYLAND_DISPLAY");
    let saved_display = std::env::var_os("DISPLAY");
    std::env::remove_var("WAYLAND_DISPLAY");
    std::env::remove_var("DISPLAY");

    let result = std::panic::catch_unwind(|| {
        assert!(
            !maraton_verification::gui_session_available(),
            "test Core ortamında GUI değişkenleri olmamalı"
        );
        let mut allowed = HashSet::new();
        allowed.insert(my_uid());
        let session = sha256_hex(b"broker-session-no-core-env");
        let broker = ScriptedBrokerServer::start("no-core-env", session.clone(), session.clone());
        let collector = CollectorServer::start("no-core-env-collector", allowed);
        let root = temp_dir("no-core-env-root");

        let mut engine = VerificationEngine::open(&root).unwrap();
        engine
            .apply_gui_runtime_config(&production_broker_config(&collector, &broker))
            .unwrap();
        attach_live_test_clients(&mut engine, &collector, &broker);

        let evidence = engine.collect_gui("task-no-core-env").expect(
            "Core GUI değişkenleri yokken broker health/capture hash eşleşirse collect kabul edilmeli",
        );
        assert_eq!(
            evidence
                .metadata
                .get("session_id_hash")
                .and_then(|v| v.as_str()),
            Some(session.as_str())
        );
        let verified = engine.verify(&VerificationRequest {
            task_id: "task-no-core-env".into(),
            expected_result: "pencere".into(),
            actual_result: "model tamam dedi".into(),
            evidence_ids: vec![evidence.evidence_id],
            rules: vec![VerificationRule::GuiState {
                expected_window: "Broker Session Window".into(),
            }],
        });
        assert_eq!(verified.status, VerificationStatus::Verified);
        assert!(verified.verified_success);
    });

    if let Some(value) = saved_wayland {
        std::env::set_var("WAYLAND_DISPLAY", value);
    }
    if let Some(value) = saved_display {
        std::env::set_var("DISPLAY", value);
    }
    if let Err(payload) = result {
        std::panic::resume_unwind(payload);
    }
}

#[test]
fn broker_session_unavailable_is_not_verified_when_core_observer_unavailable() {
    let mut allowed = HashSet::new();
    allowed.insert(my_uid());
    let session = sha256_hex(b"broker-session-missing");
    let broker = ScriptedBrokerServer::start("no-broker-session", session.clone(), session);
    broker.session_available.store(false, Ordering::Relaxed);
    let collector = CollectorServer::start("no-broker-session-collector", allowed);
    let root = temp_dir("no-broker-session-root");

    let mut engine =
        VerificationEngine::open_with_gui_observer(&root, Arc::new(UnavailableCoreGuiObserver))
            .unwrap();
    engine
        .apply_gui_runtime_config(&production_broker_config(&collector, &broker))
        .unwrap();
    attach_live_test_clients(&mut engine, &collector, &broker);

    let err = engine.collect_gui("task-broker-no-session").unwrap_err();
    assert!(
        matches!(
            err,
            VerificationError::NotImplemented | VerificationError::Rejected(_)
        ),
        "broker oturumu yoksa fail-closed olmalı: {err}"
    );
    let result = engine.verify(&VerificationRequest {
        task_id: "task-broker-no-session".into(),
        expected_result: "pencere".into(),
        actual_result: "model tamam dedi".into(),
        evidence_ids: vec![],
        rules: vec![VerificationRule::GuiState {
            expected_window: "Broker Session Window".into(),
        }],
    });
    assert_ne!(result.status, VerificationStatus::Verified);
    assert!(!result.verified_success);
    assert!(matches!(
        result.status,
        VerificationStatus::NotImplemented | VerificationStatus::Failed
    ));
}

#[test]
fn broker_session_hash_change_fails_verification_with_unavailable_core_observer() {
    let mut allowed = HashSet::new();
    allowed.insert(my_uid());
    let session = sha256_hex(b"broker-session-stable");
    let broker = ScriptedBrokerServer::start("hash-change", session.clone(), session);
    let collector = CollectorServer::start("hash-change-collector", allowed);
    let root = temp_dir("hash-change-root");

    let mut engine =
        VerificationEngine::open_with_gui_observer(&root, Arc::new(UnavailableCoreGuiObserver))
            .unwrap();
    engine
        .apply_gui_runtime_config(&production_broker_config(&collector, &broker))
        .unwrap();
    attach_live_test_clients(&mut engine, &collector, &broker);

    let evidence = engine.collect_gui("task-hash-change").unwrap();
    *broker.health_session.lock().unwrap() = sha256_hex(b"rotated-after-collect");
    let after_change = engine.verify(&VerificationRequest {
        task_id: "task-hash-change".into(),
        expected_result: "pencere".into(),
        actual_result: "model tamam dedi".into(),
        evidence_ids: vec![evidence.evidence_id],
        rules: vec![VerificationRule::GuiState {
            expected_window: "Broker Session Window".into(),
        }],
    });
    assert_eq!(after_change.status, VerificationStatus::Failed);
    assert!(!after_change.verified_success);
}

#[test]
fn broker_down_is_fail_closed_when_core_observer_unavailable() {
    let mut allowed = HashSet::new();
    allowed.insert(my_uid());
    let session = sha256_hex(b"broker-will-stop");
    let broker = ScriptedBrokerServer::start("broker-down", session.clone(), session);
    let collector = CollectorServer::start("broker-down-collector", allowed);
    let root = temp_dir("broker-down-root");
    let dead_socket = broker.socket_path.clone();
    drop(broker);

    let mut engine =
        VerificationEngine::open_with_gui_observer(&root, Arc::new(UnavailableCoreGuiObserver))
            .unwrap();
    let cfg = maraton_verification::GuiRuntimeConfig {
        collector_socket: Some(collector.socket_path.clone()),
        collector_uid: Some(my_uid().saturating_add(1)),
        broker_socket: Some(dead_socket.clone()),
        broker_uid: Some(my_uid()),
        observation_timeout_ms: 20_000,
        screenshot_byte_limit: 16 * 1024 * 1024,
    };
    engine.apply_gui_runtime_config(&cfg).unwrap();
    engine.set_gui_portal_broker_client(Some(GuiPortalBrokerClient::new(
        dead_socket,
        Some(my_uid()),
    )));
    engine.set_gui_collector_client(Some(GuiCollectorClient::for_testing(
        collector.socket_path.clone(),
        Some(my_uid()),
        false,
    )));

    let err = engine.collect_gui("task-broker-down").unwrap_err();
    assert!(
        !matches!(err, VerificationError::NotImplemented),
        "broker kapalıyken Core oturum yokluğu NotImplemented ile maskelenmemeli: {err}"
    );
    let result = engine.verify(&VerificationRequest {
        task_id: "task-broker-down".into(),
        expected_result: "pencere".into(),
        actual_result: "model tamam dedi".into(),
        evidence_ids: vec![],
        rules: vec![VerificationRule::GuiState {
            expected_window: "Broker Session Window".into(),
        }],
    });
    assert_ne!(result.status, VerificationStatus::Verified);
    assert!(!result.verified_success);
}

#[test]
fn broker_stop_after_collect_rejects_previously_collected_evidence() {
    let mut allowed = HashSet::new();
    allowed.insert(my_uid());
    let session = sha256_hex(b"broker-session-before-stop");
    let broker = ScriptedBrokerServer::start("broker-stop-after", session.clone(), session);
    let collector = CollectorServer::start("broker-stop-after-collector", allowed);
    let root = temp_dir("broker-stop-after-root");
    let broker_socket = broker.socket_path.clone();

    let mut engine =
        VerificationEngine::open_with_gui_observer(&root, Arc::new(UnavailableCoreGuiObserver))
            .unwrap();
    assert!(!UnavailableCoreGuiObserver.live_available());
    engine
        .apply_gui_runtime_config(&production_broker_config(&collector, &broker))
        .unwrap();
    attach_live_test_clients(&mut engine, &collector, &broker);

    let evidence = engine
        .collect_gui("task-broker-stop-after")
        .expect("broker ve collector çalışırken GUI kanıtı collect edilmeli");
    assert!(
        evidence
            .content_ref
            .as_deref()
            .unwrap_or("")
            .starts_with("collector://gui/"),
        "collect edilen kanıt collector referansı taşımalı"
    );
    let evidence_id = evidence.evidence_id.clone();
    let verified_before_stop = engine.verify(&VerificationRequest {
        task_id: "task-broker-stop-after".into(),
        expected_result: "pencere".into(),
        actual_result: "model tamam dedi".into(),
        evidence_ids: vec![evidence_id.clone()],
        rules: vec![VerificationRule::GuiState {
            expected_window: "Broker Session Window".into(),
        }],
    });
    assert_eq!(
        verified_before_stop.status,
        VerificationStatus::Verified,
        "broker çalışırken collect edilen kanıt doğrulanmalı: {}",
        verified_before_stop.reason
    );
    assert!(verified_before_stop.verified_success);

    drop(broker);

    let collector_client =
        GuiCollectorClient::for_testing(collector.socket_path.clone(), Some(my_uid()), false);
    collector_client
        .health()
        .expect("broker kapandıktan sonra collector çalışmaya devam etmeli");

    let broker_health = GuiPortalBrokerClient::new(broker_socket, Some(my_uid())).health();
    let broker_err = broker_health.expect_err("kapanmış broker health yanıtı vermemeli");
    assert!(
        matches!(broker_err, VerificationError::Io(_)),
        "broker health erişilemez olmalı: {broker_err}"
    );
    let broker_err_text = broker_err.to_string();
    assert!(
        broker_err_text.contains("bağlanamadı") || broker_err_text.contains("portal broker"),
        "başarısızlık broker health erişilememesinden gelmeli: {broker_err_text}"
    );

    let result = engine.verify(&VerificationRequest {
        task_id: "task-broker-stop-after".into(),
        expected_result: "pencere".into(),
        actual_result: "model tamam dedi".into(),
        evidence_ids: vec![evidence_id],
        rules: vec![VerificationRule::GuiState {
            expected_window: "Broker Session Window".into(),
        }],
    });
    assert_ne!(
        result.status,
        VerificationStatus::Verified,
        "broker kapandıktan sonra eski GUI kanıtı Verified olmamalı: {}",
        result.reason
    );
    assert!(!result.verified_success);
    assert!(
        result.reason.contains("bağlanamadı")
            || result.reason.contains("portal broker")
            || result.reason.contains("kullanılamıyor")
            || result.reason.contains("doğrulanmamış GUI collector kökeni"),
        "verify başarısızlığı broker health yokken oturum bağının yeniden kurulamamasından gelmeli: {}",
        result.reason
    );
}

#[test]
fn production_without_broker_does_not_fall_back_to_local_helper() {
    let mut allowed = HashSet::new();
    allowed.insert(my_uid());
    let collector = CollectorServer::start("no-broker-configured-collector", allowed);
    let root = temp_dir("no-broker-configured-root");
    let observer = FakeGuiObserver::ready(fake_observation(
        "Local Helper Window",
        &sha256_hex(b"local-helper-session"),
    ));
    assert!(
        observer.live_available(),
        "erken live_available=false kontrolü production fallback korumasını maskelememeli"
    );

    let mut engine = VerificationEngine::open_with_gui_observer(&root, Arc::new(observer)).unwrap();
    let cfg = maraton_verification::GuiRuntimeConfig {
        collector_socket: Some(collector.socket_path.clone()),
        collector_uid: Some(my_uid().saturating_add(1)),
        broker_socket: None,
        broker_uid: None,
        observation_timeout_ms: 20_000,
        screenshot_byte_limit: 16 * 1024 * 1024,
    };
    engine.apply_gui_runtime_config(&cfg).unwrap();
    engine.set_gui_collector_client(Some(GuiCollectorClient::for_testing(
        collector.socket_path.clone(),
        Some(my_uid()),
        false,
    )));
    engine.set_gui_portal_broker_client(None);
    engine.allow_local_gui_helper_for_tests();

    let err = engine.collect_gui("task-no-broker-prod").unwrap_err();
    assert!(
        matches!(err, VerificationError::Security(_)),
        "production koruması yerel helper fallback'i Security ile reddetmeli: {err}"
    );
    let err_text = err.to_string();
    assert!(
        err_text.contains("yerel helper fallback reddedildi"),
        "collect production helper korumasına ulaşmalı: {err_text}"
    );
    assert!(
        !root.join("evidence").join("gui").exists(),
        "üretim yolu yerel helper workspace oluşturmamalı"
    );
    let result = engine.verify(&VerificationRequest {
        task_id: "task-no-broker-prod".into(),
        expected_result: "pencere".into(),
        actual_result: "model tamam dedi".into(),
        evidence_ids: vec![],
        rules: vec![VerificationRule::GuiState {
            expected_window: "Local Helper Window".into(),
        }],
    });
    assert_ne!(result.status, VerificationStatus::Verified);
    assert!(!result.verified_success);
}
