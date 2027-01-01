use maraton_verification::{
    default_portal_broker_socket, gui_session_available, GuiCollectorClient, GuiPortalBrokerClient,
    VerificationEngine, VerificationRequest, VerificationRule, VerificationStatus,
};
use std::fs;
use std::os::unix::fs::MetadataExt;
use std::path::PathBuf;
use std::sync::Mutex;

static ENV_LOCK: Mutex<()> = Mutex::new(());

struct EnvVarGuard {
    name: &'static str,
    previous: Option<std::ffi::OsString>,
}

impl EnvVarGuard {
    fn set(name: &'static str, value: &std::path::Path) -> Self {
        let previous = std::env::var_os(name);
        std::env::set_var(name, value);
        Self { name, previous }
    }
}

impl Drop for EnvVarGuard {
    fn drop(&mut self) {
        match self.previous.take() {
            Some(value) => std::env::set_var(self.name, value),
            None => std::env::remove_var(self.name),
        }
    }
}

fn current_uid() -> u32 {
    fs::metadata("/proc/self").unwrap().uid()
}

fn host_gui_runtime_config_path() -> PathBuf {
    if let Some(xdg) = std::env::var_os("XDG_CONFIG_HOME").filter(|value| !value.is_empty()) {
        return PathBuf::from(xdg).join("maraton").join("gui-runtime.toml");
    }
    PathBuf::from(std::env::var_os("HOME").expect("HOME yok"))
        .join(".config")
        .join("maraton")
        .join("gui-runtime.toml")
}

fn temp_root(name: &str) -> PathBuf {
    let root = std::env::temp_dir().join(format!(
        "maraton-gui-no-session-{name}-{}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    fs::create_dir_all(root.join("workspace")).unwrap();
    root
}

fn require_core_without_gui_env() {
    if std::env::var_os("MARATON_GUI_NO_SESSION").is_none() {
        panic!("oturumsuz canlı test açık komut olmadan çalıştırılamaz");
    }
    if gui_session_available() {
        panic!("Core GUI değişkenleri varken bu test çalıştırılamaz");
    }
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
        let socket = std::env::var_os("MARATON_GUI_COLLECTOR_SOCKET")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("/run/maraton-gui-collector/collector.sock"));
        let uid = std::env::var("MARATON_GUI_COLLECTOR_UID")
            .ok()
            .and_then(|raw| raw.parse().ok());
        let client = GuiCollectorClient::new(socket, uid);
        let _ = client.delete_observation(observation_id);
    }
}

/// Core sürecinde DISPLAY/WAYLAND yokken broker oturumu varsa üretim collect çalışır.
/// `DISPLAY` ve `WAYLAND_DISPLAY` temizlenerek çalıştırılır:
/// `MARATON_GUI_NO_SESSION=1 cargo test -p maraton-verification --test gui_no_session --offline -- --ignored --nocapture`
#[test]
#[ignore = "Core GUI değişkenleri yokken broker-first üretim yolu; SKIPPED/IGNORED. DISPLAY/WAYLAND_DISPLAY temizlenmeli ve MARATON_GUI_NO_SESSION=1"]
fn live_core_without_gui_env_uses_broker_session() {
    let _guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    require_core_without_gui_env();
    let socket = default_portal_broker_socket().expect("XDG_RUNTIME_DIR yok");
    if !socket.exists() {
        panic!("UNVERIFIED: kurulu portal broker socket yok");
    }
    let root = temp_root("broker-first");
    let mut engine =
        VerificationEngine::open_production_with_file_scope(&root, &root.join("workspace"))
            .unwrap();
    let evidence = engine.collect_gui("task-core-no-gui-env").unwrap_or_else(|error| {
        panic!("Core GUI değişkenleri yokken broker oturumu varsa collect başarısız olmamalı: {error}");
    });
    let screenshot_ref = evidence
        .content_ref
        .clone()
        .expect("screenshot content_ref");
    let _cleanup = CollectorObservationCleanup::from_ref(&screenshot_ref);
    assert!(
        screenshot_ref.starts_with("collector://gui/"),
        "üretim yolu collector referansı üretmeli"
    );
    assert!(
        !root.join("evidence").join("gui").exists(),
        "broker yolu yerel evidence/gui oluşturmamalı"
    );
    let focused = evidence
        .metadata
        .get("focused_window")
        .and_then(|value| value.as_str())
        .unwrap_or("")
        .to_string();
    assert!(!focused.is_empty());
    let verified = engine.verify(&VerificationRequest {
        task_id: "task-core-no-gui-env".into(),
        expected_result: "pencere".into(),
        actual_result: "model tamam dedi".into(),
        evidence_ids: vec![evidence.evidence_id],
        rules: vec![VerificationRule::GuiState {
            expected_window: focused,
        }],
    });
    assert_eq!(verified.status, VerificationStatus::Verified);
    assert!(verified.verified_success);
}

/// Broker kapalıyken Core GUI değişkenleri olmasa da üretim yolu fail-closed kalır.
#[test]
#[ignore = "Broker yokken fail-closed; SKIPPED/IGNORED. DISPLAY/WAYLAND_DISPLAY temizlenmeli ve MARATON_GUI_NO_SESSION=1"]
fn live_collect_gui_without_broker_fails_closed() {
    let _guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    require_core_without_gui_env();
    let host_runtime = host_gui_runtime_config_path();
    let host_runtime_before = fs::read(&host_runtime).ok();
    let installed_broker = default_portal_broker_socket().expect("XDG_RUNTIME_DIR yok");
    assert!(
        installed_broker.exists(),
        "canlı ortamda kurulu broker socket bulunmalı: {}",
        installed_broker.display()
    );
    let installed_health =
        GuiPortalBrokerClient::new(installed_broker.clone(), Some(current_uid()))
            .health()
            .expect("kurulu broker test başında sağlıklı olmalı");
    assert!(installed_health.session_available);

    let root = temp_root("broker-down");
    let missing = root.join("missing-broker.sock");
    assert!(
        !missing.exists(),
        "eksik broker socket yolu oluşmamalı: {}",
        missing.display()
    );
    let _broker_override = EnvVarGuard::set("MARATON_GUI_PORTAL_BROKER_SOCKET", &missing);
    assert_eq!(
        std::env::var_os("MARATON_GUI_PORTAL_BROKER_SOCKET").as_deref(),
        Some(missing.as_os_str()),
        "broker-down override test süresince korunmalı"
    );
    let mut engine =
        VerificationEngine::open_production_with_file_scope(&root, &root.join("workspace"))
            .unwrap();
    let err = engine.collect_gui("task-no-broker").unwrap_err();
    let err_text = err.to_string();
    assert!(
        err_text.contains(&missing.display().to_string()),
        "hata beklenen eksik broker socket'inden gelmeli: {err_text}"
    );
    assert!(
        !err_text.contains(&installed_broker.display().to_string()),
        "test gerçek kurulu broker'a bağlanmamalı: {err_text}"
    );
    assert!(
        !root.join("evidence").join("gui").exists(),
        "broker yokken yerel evidence/gui oluşmamalı: {err}"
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
    assert!(
        installed_broker.exists(),
        "test kurulu broker socket'ini kaldırmamalı"
    );
    let still_healthy = GuiPortalBrokerClient::new(installed_broker.clone(), Some(current_uid()))
        .health()
        .expect("test kurulu broker servisini durdurmamalı");
    assert!(still_healthy.session_available);
    assert_eq!(
        fs::read(&host_runtime).ok(),
        host_runtime_before,
        "test host gui-runtime.toml dosyasını değiştirmemeli"
    );
}
