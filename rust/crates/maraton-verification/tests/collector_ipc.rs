use maraton_verification::{
    ensure_private_storage_dir, handle_client_connection, sha256_hex, CollectorServerConfig,
    FakeGuiObserver, GuiCollectorClient, GuiObservation, VerificationEngine, VerificationError,
    VerificationRequest, VerificationRule, VerificationStatus,
};
use std::collections::HashSet;
use std::fs;
use std::io::{Read, Write};
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

const TINY_PNG: &[u8] = &[
    0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x48, 0x44, 0x52,
    0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1F, 0x15, 0xC4,
    0x89, 0x00, 0x00, 0x00, 0x0A, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9C, 0x63, 0x00, 0x01, 0x00, 0x00,
    0x05, 0x00, 0x01, 0x0D, 0x0A, 0x2D, 0xB4, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45, 0x4E, 0x44, 0xAE,
    0x42, 0x60, 0x82,
];

fn temp_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "maraton-ipc-{name}-{}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    fs::create_dir_all(&dir).unwrap();
    dir
}

struct TestServer {
    socket_path: PathBuf,
    storage_dir: PathBuf,
    stop: Arc<AtomicBool>,
    handle: Option<thread::JoinHandle<()>>,
}

impl TestServer {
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
            storage_dir: storage_dir.clone(),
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
            storage_dir,
            stop,
            handle: Some(handle),
        }
    }

    fn shutdown(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
        let _ = fs::remove_file(&self.socket_path);
    }
}

impl Drop for TestServer {
    fn drop(&mut self) {
        self.shutdown();
    }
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

fn my_uid() -> u32 {
    unsafe { libc::geteuid() }
}

fn has_local_screenshots(root: &Path) -> bool {
    let gui_dir = root.join("evidence").join("gui");
    if !gui_dir.exists() {
        return false;
    }
    fs::read_dir(gui_dir)
        .unwrap()
        .filter_map(|e| e.ok())
        .any(|e| e.path().join("screenshot.png").exists())
}

#[test]
fn production_client_rejects_same_uid_collector_server() {
    let mut allowed = HashSet::new();
    allowed.insert(my_uid());
    let server = TestServer::start("same-uid-reject", allowed);
    let client = GuiCollectorClient::new(server.socket_path.clone(), None);
    let err = client.health().unwrap_err();
    assert!(
        matches!(err, VerificationError::Security(_)),
        "aynı UID collector üretim istemcisinde reddedilmeli: {err}"
    );
}

#[test]
fn collector_ipc_rejects_unauthorized_client_uid() {
    let mut allowed = HashSet::new();
    allowed.insert(my_uid().saturating_add(1));
    let server = TestServer::start("unauth-uid", allowed);
    let client = GuiCollectorClient::for_testing(server.socket_path.clone(), None, false);
    let err = client.health().unwrap_err();
    assert!(matches!(err, VerificationError::Security(_)));
}

#[test]
fn collector_ipc_empty_allowlist_rejects_client() {
    let server = TestServer::start("empty-allowlist", HashSet::new());
    let client = GuiCollectorClient::for_testing(server.socket_path.clone(), None, false);
    let err = client.health().unwrap_err();
    assert!(
        matches!(err, VerificationError::Security(_)),
        "boş allowlist fail-closed olmalı: {err}"
    );
}

#[test]
fn collector_server_refuses_empty_allowlist() {
    let base = temp_dir("empty-allowlist-start");
    let config = CollectorServerConfig {
        socket_path: base.join("collector.sock"),
        storage_dir: base.join("storage"),
        allowed_client_uids: HashSet::new(),
        socket_mode: 0o600,
    };
    ensure_private_storage_dir(&config.storage_dir).unwrap();
    let err = maraton_verification::run_collector_server(config).unwrap_err();
    assert!(
        matches!(err, VerificationError::Security(_)),
        "boş allowlist ile collector başlamamalı: {err}"
    );
}

#[test]
fn collector_ipc_unauthorized_uid_returns_security_when_client_write_is_delayed() {
    let mut allowed = HashSet::new();
    allowed.insert(my_uid().saturating_add(1));
    let server = TestServer::start("unauth-uid-delay", allowed);
    let client = GuiCollectorClient::for_testing(server.socket_path.clone(), None, false);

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
            "gecikmeli yetkisiz collector yazması bağlantı kapanışıyla düşmemeli (tur {round}): {write_result:?}"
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
            body.contains("\"code\":\"security\"") || body.contains("yetkisiz"),
            "gecikmeli yetkisiz collector istemcisi Security çerçevesi almalı (tur {round}): {body}"
        );
        drop(stream);
        let err = client.health().unwrap_err();
        assert!(
            matches!(err, VerificationError::Security(_)),
            "üretim collector istemcisi gecikmeli turdan sonra da Security dönmeli: {err}"
        );
    }
}

#[test]
fn collector_ipc_held_unauthorized_connection_does_not_block_next_client() {
    let mut allowed = HashSet::new();
    allowed.insert(my_uid().saturating_add(1));
    let server = TestServer::start("unauth-uid-hold", allowed);
    let client = GuiCollectorClient::for_testing(server.socket_path.clone(), None, false);

    let held = UnixStream::connect(&server.socket_path).unwrap();
    thread::sleep(Duration::from_millis(25));
    let started = Instant::now();
    let err = client.health().unwrap_err();
    let elapsed = started.elapsed();
    drop(held);
    assert!(
        matches!(err, VerificationError::Security(_)),
        "tutulan yetkisiz collector bağlantısı sonraki istemciye Security dönmeli: {err}"
    );
    assert!(
        elapsed < Duration::from_millis(800),
        "tutulan yetkisiz collector bağlantısı sonraki istemciyi drain süresince bekletmemeli: {elapsed:?}"
    );
}

#[test]
fn collector_ipc_stores_reads_and_deletes_observation() {
    let mut allowed = HashSet::new();
    allowed.insert(my_uid());
    let server = TestServer::start("roundtrip", allowed);
    let client = GuiCollectorClient::for_testing(server.socket_path.clone(), Some(my_uid()), false);

    let health = client.health().unwrap();
    assert_eq!(health.collector_uid, my_uid());
    assert_eq!(health.observations_count, 0);

    let obs_id = "gui-1234567890abcdef1234567890abcdef";
    let stored = client
        .store_observation(
            obs_id,
            "task-1",
            &sha256_hex(b"test-session"),
            &maraton_verification::now_rfc3339(),
            TINY_PNG,
        )
        .unwrap();
    assert_eq!(stored.observation_id, obs_id);
    assert_eq!(stored.screenshot_sha256, sha256_hex(TINY_PNG));
    assert_eq!(
        stored.storage_ref,
        GuiCollectorClient::collector_ref(obs_id)
    );

    let dir_meta = fs::symlink_metadata(server.storage_dir.join(obs_id)).unwrap();
    assert_eq!(dir_meta.permissions().mode() & 0o777, 0o700);
    assert_eq!(dir_meta.uid(), my_uid());
    let shot_meta =
        fs::symlink_metadata(server.storage_dir.join(obs_id).join("screenshot.png")).unwrap();
    assert_eq!(shot_meta.permissions().mode() & 0o777, 0o600);

    let duplicate = client.store_observation(
        obs_id,
        "task-1",
        &sha256_hex(b"test-session"),
        &maraton_verification::now_rfc3339(),
        TINY_PNG,
    );
    assert!(matches!(duplicate, Err(VerificationError::Security(_))));

    let bad_png = client.store_observation(
        "gui-abcdef1234567890abcdef1234567890",
        "task-1",
        &sha256_hex(b"test-session"),
        &maraton_verification::now_rfc3339(),
        b"not-a-png",
    );
    assert!(bad_png.is_err());

    let bytes = client.read_screenshot(obs_id).unwrap();
    assert_eq!(bytes, TINY_PNG);

    let (ids, orphans) = client.list_observations().unwrap();
    assert_eq!(ids, vec![obs_id.to_string()]);
    assert!(orphans.is_empty());

    client.delete_observation(obs_id).unwrap();
    let (ids_after, _) = client.list_observations().unwrap();
    assert!(ids_after.is_empty());
}

#[test]
fn engine_collect_and_verify_via_collector_ipc() {
    let mut allowed = HashSet::new();
    allowed.insert(my_uid());
    let mut server = TestServer::start("engine-ipc", allowed);
    let root = temp_dir("engine-root");
    let client = GuiCollectorClient::for_testing(server.socket_path.clone(), Some(my_uid()), false);

    let mut engine = VerificationEngine::open_with_gui_observer(
        &root,
        Arc::new(FakeGuiObserver::ready(observation("Maraton Settings"))),
    )
    .unwrap();
    engine.set_gui_collector_client(Some(client.clone()));
    engine.allow_local_gui_helper_for_tests();

    let evidence = engine.collect_gui("task-ipc").unwrap();
    assert!(evidence
        .content_ref
        .as_deref()
        .unwrap()
        .starts_with("collector://gui/"));
    assert!(
        !has_local_screenshots(&root),
        "remote collector modunda yerel screenshot.png bırakılmamalı"
    );
    assert!(engine.gui_orphan_observations().is_empty());

    let verified = engine.verify(&VerificationRequest {
        task_id: "task-ipc".into(),
        expected_result: "pencere".into(),
        actual_result: "model tamam dedi".into(),
        evidence_ids: vec![evidence.evidence_id.clone()],
        rules: vec![VerificationRule::GuiState {
            expected_window: "Maraton Settings".into(),
        }],
    });
    assert_eq!(verified.status, VerificationStatus::Verified);
    assert!(verified.verified_success);

    // Final audit failure must roll back remote collector storage as well.
    engine.fail_next_gui_collected_audit();
    assert!(engine.collect_gui("task-ipc-fail").is_err());
    let (ids, _) = client.list_observations().unwrap();
    assert_eq!(
        ids.len(),
        1,
        "rollback yalnızca başarısız observation'ı silmeli"
    );

    // Disconnecting the collector must fail closed during revalidation.
    server.shutdown();
    let after_disconnect = engine.verify(&VerificationRequest {
        task_id: "task-ipc".into(),
        expected_result: "pencere".into(),
        actual_result: "model tamam dedi".into(),
        evidence_ids: vec![evidence.evidence_id],
        rules: vec![VerificationRule::GuiState {
            expected_window: "Maraton Settings".into(),
        }],
    });
    assert_eq!(after_disconnect.status, VerificationStatus::Failed);
    assert!(!after_disconnect.verified_success);
}

#[test]
#[ignore = "sudo ./deploy/install-gui-collector.sh kurulumu sonrası çalıştırın"]
fn installed_separate_uid_collector_blocks_same_uid_host_access() {
    let client = GuiCollectorClient::from_env()
        .expect("env okunmalı")
        .expect("MARATON_GUI_COLLECTOR_SOCKET ayarlı olmalı");
    let health = client
        .health()
        .expect("ayrı UID collector erişilebilir olmalı");
    assert_ne!(
        health.collector_uid,
        my_uid(),
        "collector ayrı host UID'de çalışmalı"
    );

    let obs_id = format!("gui-{}", uuid::Uuid::new_v4().simple());
    let stored = client
        .store_observation(
            &obs_id,
            "task-live-uid",
            &sha256_hex(b"live-session"),
            &maraton_verification::now_rfc3339(),
            TINY_PNG,
        )
        .unwrap();
    assert_eq!(stored.collector_uid, health.collector_uid);

    // Current host UID must be denied direct access to collector storage.
    let err = fs::read_dir("/var/lib/maraton-gui-collector").unwrap_err();
    assert_eq!(err.kind(), std::io::ErrorKind::PermissionDenied);

    let bytes = client.read_screenshot(&obs_id).unwrap();
    assert_eq!(bytes, TINY_PNG);
    client.delete_observation(&obs_id).unwrap();
}
