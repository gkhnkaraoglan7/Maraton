use maraton_verification::{
    gui_session_available, sha256_hex, GuiCollectorClient, GuiPortalBrokerClient,
    VerificationEngine, VerificationRequest, VerificationRule, VerificationStatus,
    GUI_COLLECTOR_SOCKET_ENV,
};
use std::fs;
use std::io::ErrorKind;
use std::os::unix::fs::MetadataExt;
use std::path::PathBuf;

fn current_uid() -> u32 {
    fs::metadata("/proc/self").unwrap().uid()
}

fn temp_root(name: &str) -> PathBuf {
    let root = std::env::temp_dir().join(format!(
        "maraton-gui-live-{name}-{}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    fs::create_dir_all(root.join("workspace")).unwrap();
    root
}

/// Canlı GUI collector testi. Varsayılan `cargo test` bu testi ignored olarak raporlar.
/// GNOME/Wayland canlı doğrulama:
/// `MARATON_GUI_LIVE=1 cargo test -p maraton-verification --test gui_live --offline -- --ignored --nocapture`
#[test]
#[ignore = "canlı GUI testi; SKIPPED/IGNORED. Çalıştırmak için: MARATON_GUI_LIVE=1 cargo test -p maraton-verification --test gui_live --offline -- --ignored --nocapture"]
fn live_gui_observation_binds_window_and_screenshot_or_fails_closed() {
    if std::env::var_os("MARATON_GUI_LIVE").is_none() {
        panic!("canlı GUI testi açık komut olmadan çalıştırılamaz");
    }
    if !gui_session_available() {
        panic!("GUI oturumu yok; canlı GUI testi başarılı sayılamaz");
    }

    let root = temp_root("observe");
    let mut engine = VerificationEngine::open(&root).unwrap();
    let evidence = engine.collect_gui("task-live").unwrap_or_else(|error| {
        panic!("GUI oturumu var; canlı collector hatası test başarısızlığıdır: {error}");
    });

    let focused = evidence
        .metadata
        .get("focused_window")
        .and_then(|value| value.as_str())
        .unwrap_or("")
        .to_string();
    assert!(!focused.is_empty());
    let screenshot_hash = evidence
        .metadata
        .get("screenshot_hash")
        .and_then(|value| value.as_str())
        .unwrap_or("");
    assert_eq!(screenshot_hash.len(), 64);
    let screenshot_ref = evidence
        .content_ref
        .clone()
        .expect("screenshot content_ref");
    let _collector_cleanup = CollectorObservationCleanup::from_ref(&screenshot_ref);
    assert_live_screenshot(&root, &screenshot_ref, screenshot_hash);
    assert_eq!(evidence.task_id, "task-live");
    assert_eq!(evidence.collector_id, "gui-evidence-collector");

    let verified = engine.verify(&VerificationRequest {
        task_id: "task-live".into(),
        expected_result: "pencere".into(),
        actual_result: "model tamam dedi".into(),
        evidence_ids: vec![evidence.evidence_id.clone()],
        rules: vec![VerificationRule::GuiState {
            expected_window: focused,
        }],
    });
    assert_eq!(verified.status, VerificationStatus::Verified);
    assert!(verified.verified_success);

    let failed = engine.verify(&VerificationRequest {
        task_id: "task-live".into(),
        expected_result: "pencere".into(),
        actual_result: "model tamam dedi".into(),
        evidence_ids: vec![evidence.evidence_id],
        rules: vec![VerificationRule::GuiState {
            expected_window: "definitely-not-a-real-window-title-zz".into(),
        }],
    });
    assert_eq!(failed.status, VerificationStatus::Failed);
    assert!(!failed.verified_success);
}

/// Canlı portal broker + memfd + ayrı UID collector.
/// `MARATON_GUI_LIVE=1 cargo test -p maraton-verification --test gui_live --offline -- --ignored --nocapture`
#[test]
#[ignore = "canlı GUI broker testi; SKIPPED/IGNORED. Çalıştırmak için: MARATON_GUI_LIVE=1 cargo test -p maraton-verification --test gui_live --offline -- --ignored --nocapture"]
fn live_portal_broker_memfd_collects_via_separate_uid_collector() {
    if std::env::var_os("MARATON_GUI_LIVE").is_none() {
        panic!("canlı GUI testi açık komut olmadan çalıştırılamaz");
    }
    if !gui_session_available() {
        panic!("GUI oturumu yok; canlı GUI testi başarılı sayılamaz");
    }
    let collector = GuiCollectorClient::from_env()
        .expect("collector ortamı okunmalı")
        .expect("MARATON_GUI_COLLECTOR_SOCKET ayarlı olmalı");
    let health = collector
        .health()
        .expect("ayrı UID collector erişilebilir olmalı");
    assert_ne!(
        health.collector_uid,
        current_uid(),
        "collector ayrı host UID'de çalışmalı"
    );

    let mut broker = LiveBrokerProcess::start();
    let broker_client = GuiPortalBrokerClient::new(broker.socket_path.clone(), Some(current_uid()));
    let broker_health = broker
        .wait_until_healthy(&broker_client)
        .expect("canlı portal broker sağlık yanıtı vermeli");
    assert_eq!(broker_health.broker_uid, current_uid());
    assert!(broker_health.session_available);

    let root = temp_root("broker-memfd");
    let mut engine = VerificationEngine::open(&root).unwrap();
    engine.set_gui_portal_broker_client(Some(broker_client));
    engine.set_gui_collector_client(Some(collector));
    let evidence = engine
        .collect_gui("task-live-broker")
        .unwrap_or_else(|error| {
            panic!("canlı portal broker + memfd collector hatası test başarısızlığıdır: {error}");
        });
    let screenshot_ref = evidence
        .content_ref
        .clone()
        .expect("screenshot content_ref");
    let _collector_cleanup = CollectorObservationCleanup::from_ref(&screenshot_ref);
    assert!(
        screenshot_ref.starts_with("collector://gui/"),
        "broker yolu kalıcı screenshot'ı ayrı UID collector'da tutmalı"
    );
    assert!(
        !root.join("evidence").join("gui").exists(),
        "canlı broker + memfd akışında yerel evidence/gui dizini oluşturulmamalı"
    );
    let screenshot_hash = evidence
        .metadata
        .get("screenshot_hash")
        .and_then(|value| value.as_str())
        .unwrap_or("");
    assert_live_screenshot(&root, &screenshot_ref, screenshot_hash);

    let focused = evidence
        .metadata
        .get("focused_window")
        .and_then(|value| value.as_str())
        .unwrap_or("")
        .to_string();
    assert!(!focused.is_empty());
    let verified = engine.verify(&VerificationRequest {
        task_id: "task-live-broker".into(),
        expected_result: "pencere".into(),
        actual_result: "model tamam dedi".into(),
        evidence_ids: vec![evidence.evidence_id],
        rules: vec![VerificationRule::GuiState {
            expected_window: focused,
        }],
    });
    assert_eq!(verified.status, VerificationStatus::Verified);
    assert!(verified.verified_success);
    assert!(
        broker.child_still_running(),
        "canlı capture sonrası portal broker süreci ayakta kalmalı"
    );
}

struct LiveBrokerProcess {
    child: std::process::Child,
    socket_path: PathBuf,
    dir: PathBuf,
}

impl LiveBrokerProcess {
    fn start() -> Self {
        let dir = temp_root("broker-proc");
        let socket_path = dir.join("broker.sock");
        let bin = std::env::var_os("CARGO_BIN_EXE_maraton-gui-portal-broker")
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                    .join("../../target/debug/maraton-gui-portal-broker")
            });
        let mut child = std::process::Command::new(&bin)
            .arg("--socket")
            .arg(&socket_path)
            .arg("--allow-uid")
            .arg(current_uid().to_string())
            .arg("--socket-mode")
            .arg("0600")
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .unwrap_or_else(|error| {
                panic!("portal broker başlatılamadı ({}): {error}", bin.display())
            });
        let started = std::time::Instant::now();
        while started.elapsed() < std::time::Duration::from_secs(5) {
            if let Some(status) = child.try_wait().ok().flatten() {
                let stderr = drain_child_stderr(&mut child);
                panic!("portal broker soket oluşmadan çıktı ({status}): {stderr}");
            }
            if socket_path.exists() {
                return Self {
                    child,
                    socket_path,
                    dir,
                };
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        let _ = child.kill();
        let _ = child.wait();
        let stderr = drain_child_stderr(&mut child);
        panic!(
            "portal broker soketi oluşmadı: {} {stderr}",
            socket_path.display()
        );
    }

    fn wait_until_healthy(
        &mut self,
        client: &GuiPortalBrokerClient,
    ) -> Result<maraton_verification::BrokerHealth, String> {
        let started = std::time::Instant::now();
        let mut last = String::from("broker sağlık denemesi yapılmadı");
        while started.elapsed() < std::time::Duration::from_secs(5) {
            if let Some(status) = self.child.try_wait().ok().flatten() {
                let stderr = drain_child_stderr(&mut self.child);
                return Err(format!(
                    "portal broker sağlık öncesi çıktı ({status}): {stderr}"
                ));
            }
            match client.health() {
                Ok(health) => return Ok(health),
                Err(error) => last = error.to_string(),
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        Err(last)
    }

    fn child_still_running(&mut self) -> bool {
        matches!(self.child.try_wait(), Ok(None))
    }
}

fn drain_child_stderr(child: &mut std::process::Child) -> String {
    let Some(mut stderr) = child.stderr.take() else {
        return String::new();
    };
    let mut buf = String::new();
    let _ = std::io::Read::read_to_string(&mut stderr, &mut buf);
    buf
}

impl Drop for LiveBrokerProcess {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = fs::remove_file(&self.socket_path);
        let _ = fs::remove_dir_all(&self.dir);
    }
}

fn assert_live_screenshot(root: &std::path::Path, screenshot_ref: &str, screenshot_hash: &str) {
    if let Some(observation_id) = GuiCollectorClient::parse_collector_ref(screenshot_ref) {
        assert!(
            std::env::var_os(GUI_COLLECTOR_SOCKET_ENV).is_some(),
            "collector:// referansı ayrı UID collector ortamı olmadan üretilemez"
        );
        let client = GuiCollectorClient::from_env()
            .expect("collector ortamı okunmalı")
            .expect("MARATON_GUI_COLLECTOR_SOCKET ayarlı olmalı");
        let bytes = client
            .read_screenshot(observation_id)
            .expect("canlı screenshot ayrı UID collector üzerinden okunmalı");
        assert_eq!(sha256_hex(&bytes), screenshot_hash);
        let local_copy = root
            .join("evidence")
            .join("gui")
            .join(observation_id)
            .join("screenshot.png");
        assert!(
            !local_copy.is_file(),
            "ayrı UID collector aktifken kalıcı screenshot yerel observation dizininde durmamalı"
        );
        if std::path::Path::new("/var/lib/maraton-gui-collector").exists() {
            let err = fs::read_dir("/var/lib/maraton-gui-collector").unwrap_err();
            assert_eq!(err.kind(), ErrorKind::PermissionDenied);
        }
        return;
    }
    assert!(root.join(screenshot_ref).is_file());
}

struct CollectorObservationCleanup {
    observation_id: Option<String>,
}

impl CollectorObservationCleanup {
    fn from_ref(screenshot_ref: &str) -> Self {
        Self {
            observation_id: GuiCollectorClient::parse_collector_ref(screenshot_ref)
                .map(ToOwned::to_owned),
        }
    }
}

impl Drop for CollectorObservationCleanup {
    fn drop(&mut self) {
        let Some(observation_id) = self.observation_id.as_deref() else {
            return;
        };
        if let Ok(Some(client)) = GuiCollectorClient::from_env() {
            let _ = client.delete_observation(observation_id);
        }
    }
}
