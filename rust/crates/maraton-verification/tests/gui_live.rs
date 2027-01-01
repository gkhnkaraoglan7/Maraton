use maraton_verification::{
    default_portal_broker_socket, gui_session_available, sha256_hex, GuiCollectorClient,
    GuiPortalBrokerClient, VerificationEngine, VerificationRequest, VerificationRule,
    VerificationStatus, DEFAULT_GUI_COLLECTOR_SOCKET, GUI_COLLECTOR_SOCKET_ENV,
};
use std::fs;
use std::io::ErrorKind;
use std::os::unix::fs::MetadataExt;
use std::path::PathBuf;
use std::sync::{Mutex, MutexGuard, OnceLock};

fn systemd_broker_lock() -> MutexGuard<'static, ()> {
    static LOCK: OnceLock<Mutex<()>> = OnceLock::new();
    LOCK.get_or_init(|| Mutex::new(()))
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn env_runtime_lock() -> MutexGuard<'static, ()> {
    static LOCK: OnceLock<Mutex<()>> = OnceLock::new();
    LOCK.get_or_init(|| Mutex::new(()))
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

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

fn host_gui_runtime_config_path() -> PathBuf {
    if let Some(xdg) = std::env::var_os("XDG_CONFIG_HOME").filter(|value| !value.is_empty()) {
        return PathBuf::from(xdg).join("maraton").join("gui-runtime.toml");
    }
    PathBuf::from(std::env::var_os("HOME").expect("HOME yok"))
        .join(".config")
        .join("maraton")
        .join("gui-runtime.toml")
}

fn wait_for_installed_broker_socket(socket: &std::path::Path) -> bool {
    let started = std::time::Instant::now();
    while started.elapsed() < std::time::Duration::from_secs(5) {
        if socket.exists() {
            return true;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    socket.exists()
}

struct InstalledBrokerRestore;

impl Drop for InstalledBrokerRestore {
    fn drop(&mut self) {
        let _ = std::process::Command::new("systemctl")
            .args(["--user", "start", "maraton-gui-portal-broker.service"])
            .status();
    }
}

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
    engine.set_gui_collector_client(None);
    engine.set_gui_portal_broker_client(None);
    engine.allow_insecure_local_gui_storage_for_tests();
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
    assert!(
        std::env::var_os(GUI_COLLECTOR_SOCKET_ENV).is_some(),
        "broker canlı testi collector socket olmadan başarısızdır"
    );
    let collector = GuiCollectorClient::from_env()
        .expect("collector ortamı okunmalı")
        .expect("MARATON_GUI_COLLECTOR_SOCKET ayarlı olmalı");
    let health = collector
        .health()
        .unwrap_or_else(|error| panic!("collector health başarısız: {error}"));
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
    assert!(
        engine
            .audit_records()
            .unwrap()
            .iter()
            .all(|record| { !record.detail.contains("yerel helper") }),
        "broker canlı testi yerel helper fallback kullanmamalı"
    );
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

/// Kurulu systemd kullanıcı servisi doğrulaması. Servis yoksa başarılı sayılmaz.
/// `MARATON_GUI_SYSTEMD_LIVE=1 cargo test -p maraton-verification --test gui_live --offline -- --ignored --nocapture live_systemd`
#[test]
#[ignore = "kurulu systemd portal broker testi; servis yoksa UNVERIFIED. Çalıştırmak için: MARATON_GUI_SYSTEMD_LIVE=1"]
fn live_systemd_portal_broker_collects_via_separate_uid_collector() {
    let _systemd_guard = systemd_broker_lock();
    if std::env::var_os("MARATON_GUI_SYSTEMD_LIVE").is_none() {
        panic!("UNVERIFIED: systemd canlı testi açık komut olmadan çalıştırılamaz");
    }
    if !gui_session_available() {
        panic!("GUI oturumu yok; systemd canlı testi başarılı sayılamaz");
    }
    let socket = default_portal_broker_socket().expect("XDG_RUNTIME_DIR yok; UNVERIFIED");
    if !wait_for_installed_broker_socket(&socket) {
        panic!(
            "UNVERIFIED: kurulu portal broker socket yok: {}",
            socket.display()
        );
    }
    let collector_socket = std::env::var_os(GUI_COLLECTOR_SOCKET_ENV)
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(DEFAULT_GUI_COLLECTOR_SOCKET));
    if !collector_socket.exists() {
        panic!(
            "UNVERIFIED: collector socket yok: {}",
            collector_socket.display()
        );
    }
    let collector_uid = std::env::var("MARATON_GUI_COLLECTOR_UID")
        .ok()
        .and_then(|raw| raw.parse().ok());
    let collector = GuiCollectorClient::new(collector_socket, collector_uid);
    let health = collector
        .health()
        .unwrap_or_else(|error| panic!("collector health başarısız: {error}"));
    assert_ne!(health.collector_uid, current_uid());

    let broker = GuiPortalBrokerClient::new(socket.clone(), Some(current_uid()));
    let broker_health = broker
        .health()
        .unwrap_or_else(|error| panic!("broker health başarısız: {error}"));
    assert_eq!(broker_health.broker_uid, current_uid());
    assert!(broker_health.session_available);

    let root = temp_root("systemd-broker");
    let mut engine = VerificationEngine::open(&root).unwrap();
    engine.set_gui_portal_broker_client(Some(broker));
    engine.set_gui_collector_client(Some(collector));
    let evidence = engine
        .collect_gui("task-live-systemd")
        .unwrap_or_else(|error| {
            panic!("systemd broker capture başarısız: {error}");
        });
    let screenshot_ref = evidence
        .content_ref
        .clone()
        .expect("screenshot content_ref");
    let _cleanup = CollectorObservationCleanup::from_ref(&screenshot_ref);
    assert!(screenshot_ref.starts_with("collector://gui/"));
    assert!(!root.join("evidence").join("gui").exists());
    let screenshot_hash = evidence
        .metadata
        .get("screenshot_hash")
        .and_then(|value| value.as_str())
        .unwrap_or("");
    assert_live_screenshot(&root, &screenshot_ref, screenshot_hash);
    let still = GuiPortalBrokerClient::new(socket, Some(current_uid()))
        .health()
        .expect("capture sonrası broker çalışmaya devam etmeli");
    assert!(still.session_available);
}

#[test]
#[ignore = "canlı paralel GUI gözlemi; SKIPPED/IGNORED"]
fn live_three_parallel_broker_observations_are_serialized() {
    if std::env::var_os("MARATON_GUI_LIVE").is_none() {
        panic!("canlı GUI testi açık komut olmadan çalıştırılamaz");
    }
    if !gui_session_available() {
        panic!("GUI oturumu yok");
    }
    let collector = GuiCollectorClient::from_env()
        .expect("collector ortamı okunmalı")
        .expect("collector socket gerekli");
    collector.health().expect("collector health");
    let mut broker = LiveBrokerProcess::start();
    let client = GuiPortalBrokerClient::new(broker.socket_path.clone(), Some(current_uid()));
    broker.wait_until_healthy(&client).expect("broker health");
    let socket = broker.socket_path.clone();
    let handles: Vec<_> = (0..3)
        .map(|idx| {
            let socket = socket.clone();
            let collector = collector.clone();
            std::thread::spawn(move || {
                let root = temp_root(&format!("parallel-{idx}"));
                let mut engine = VerificationEngine::open(&root).unwrap();
                engine.set_gui_portal_broker_client(Some(GuiPortalBrokerClient::new(
                    socket,
                    Some(current_uid()),
                )));
                engine.set_gui_collector_client(Some(collector));
                let evidence = engine
                    .collect_gui(&format!("task-parallel-{idx}"))
                    .unwrap_or_else(|error| panic!("paralel gözlem {idx} başarısız: {error}"));
                let screenshot_ref = evidence.content_ref.clone().unwrap();
                let _cleanup = CollectorObservationCleanup::from_ref(&screenshot_ref);
                assert!(screenshot_ref.starts_with("collector://gui/"));
                assert!(!root.join("evidence").join("gui").exists());
                evidence
                    .metadata
                    .get("screenshot_hash")
                    .and_then(|value| value.as_str())
                    .unwrap_or("")
                    .to_string()
            })
        })
        .collect();
    for handle in handles {
        let hash = handle.join().expect("paralel gözlem panikledi");
        assert_eq!(hash.len(), 64);
    }
}

#[test]
#[ignore = "broker durunca fail-closed; SKIPPED/IGNORED"]
fn live_production_fails_closed_when_broker_is_down() {
    let _env_lock = env_runtime_lock();
    let _systemd_guard = systemd_broker_lock();
    if std::env::var_os("MARATON_GUI_LIVE").is_none() {
        panic!("canlı GUI testi açık komut olmadan çalıştırılamaz");
    }
    let host_runtime = host_gui_runtime_config_path();
    let host_runtime_before = fs::read(&host_runtime).ok();
    let installed_broker = default_portal_broker_socket().expect("XDG_RUNTIME_DIR yok");
    assert!(
        wait_for_installed_broker_socket(&installed_broker),
        "canlı ortamda kurulu broker socket bulunmalı: {}",
        installed_broker.display()
    );
    let installed_health =
        GuiPortalBrokerClient::new(installed_broker.clone(), Some(current_uid()))
            .health()
            .expect("kurulu broker test başında sağlıklı olmalı");
    assert!(installed_health.session_available);

    let root = temp_root("broker-down");
    fs::create_dir_all(root.join("config")).unwrap();
    let collector_uid = std::env::var("MARATON_GUI_COLLECTOR_UID").unwrap_or_default();
    let broker_uid = current_uid();
    let collector_line = if collector_uid.is_empty() {
        String::new()
    } else {
        format!("collector_uid = {collector_uid}\n")
    };
    let missing = root.join("missing-broker.sock");
    fs::write(
        root.join("config").join("maraton.toml"),
        format!(
            "[gui]\ncollector_socket = \"/run/maraton-gui-collector/collector.sock\"\n{collector_line}broker_socket = \"{}\"\nbroker_uid = {broker_uid}\nobservation_timeout_ms = 20000\nscreenshot_byte_limit = 16777216\n",
            missing.display()
        ),
    )
    .unwrap();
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
    let err = engine.collect_gui("task-broker-down").unwrap_err();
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
        task_id: "task-broker-down".into(),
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

#[test]
#[ignore = "kurulu broker durunca fail-closed; SKIPPED/IGNORED"]
fn live_installed_broker_stop_is_fail_closed() {
    let _env_lock = env_runtime_lock();
    let _systemd_guard = systemd_broker_lock();
    if std::env::var_os("MARATON_GUI_SYSTEMD_LIVE").is_none() {
        panic!("UNVERIFIED: systemd canlı testi açık komut olmadan çalıştırılamaz");
    }
    let socket = default_portal_broker_socket().expect("XDG_RUNTIME_DIR yok");
    if !wait_for_installed_broker_socket(&socket) {
        panic!("UNVERIFIED: kurulu portal broker socket yok");
    }
    let stop = std::process::Command::new("systemctl")
        .args(["--user", "stop", "maraton-gui-portal-broker.service"])
        .status()
        .expect("broker servisi durdurulamadı");
    assert!(stop.success(), "broker servisi durdurulamadı");
    let _restore = InstalledBrokerRestore;
    let root = temp_root("installed-broker-down");
    let mut engine =
        VerificationEngine::open_production_with_file_scope(&root, &root.join("workspace"))
            .unwrap();
    let err = engine
        .collect_gui("task-installed-broker-down")
        .unwrap_err();
    let started = std::process::Command::new("systemctl")
        .args(["--user", "start", "maraton-gui-portal-broker.service"])
        .status()
        .expect("broker servisi yeniden başlatılamadı");
    assert!(
        !root.join("evidence").join("gui").exists(),
        "broker durunca yerel evidence/gui oluşmamalı: {err}"
    );
    let result = engine.verify(&VerificationRequest {
        task_id: "task-installed-broker-down".into(),
        expected_result: "pencere".into(),
        actual_result: "model tamam dedi".into(),
        evidence_ids: vec![],
        rules: vec![VerificationRule::GuiState {
            expected_window: "Maraton".into(),
        }],
    });
    assert_ne!(result.status, VerificationStatus::Verified);
    assert!(!result.verified_success);
    assert!(started.success(), "broker servisi yeniden başlatılamadı");
    assert!(
        wait_for_installed_broker_socket(&socket),
        "broker yeniden başladıktan sonra socket oluşmalı"
    );
}

#[test]
#[ignore = "kurulu broker durunca önceki GUI kanıtı yeniden doğrulanamaz; SKIPPED/IGNORED"]
fn live_installed_broker_stop_rejects_previously_collected_evidence() {
    let _env_lock = env_runtime_lock();
    let _systemd_guard = systemd_broker_lock();
    if std::env::var_os("MARATON_GUI_SYSTEMD_LIVE").is_none() {
        panic!("UNVERIFIED: systemd canlı testi açık komut olmadan çalıştırılamaz");
    }
    if !gui_session_available() {
        panic!("GUI oturumu yok; systemd canlı testi başarılı sayılamaz");
    }
    let socket = default_portal_broker_socket().expect("XDG_RUNTIME_DIR yok");
    if !wait_for_installed_broker_socket(&socket) {
        panic!("UNVERIFIED: kurulu portal broker socket yok");
    }
    let host_runtime = host_gui_runtime_config_path();
    let host_runtime_before = fs::read(&host_runtime).ok();
    let collector_socket = std::env::var_os(GUI_COLLECTOR_SOCKET_ENV)
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(DEFAULT_GUI_COLLECTOR_SOCKET));
    if !collector_socket.exists() {
        panic!(
            "UNVERIFIED: collector socket yok: {}",
            collector_socket.display()
        );
    }

    let root = temp_root("installed-broker-stop-revalidate");
    let mut engine =
        VerificationEngine::open_production_with_file_scope(&root, &root.join("workspace"))
            .unwrap();
    let evidence = engine
        .collect_gui("task-installed-broker-stop-revalidate")
        .unwrap_or_else(|error| {
            panic!("broker çalışırken canlı GUI kanıtı collect edilmeli: {error}");
        });
    let screenshot_ref = evidence
        .content_ref
        .clone()
        .expect("screenshot content_ref");
    let _cleanup = CollectorObservationCleanup::from_ref(&screenshot_ref);
    assert!(screenshot_ref.starts_with("collector://gui/"));
    assert!(!root.join("evidence").join("gui").exists());
    let focused = evidence
        .metadata
        .get("focused_window")
        .and_then(|value| value.as_str())
        .unwrap_or("")
        .to_string();
    assert!(!focused.is_empty());
    let evidence_id = evidence.evidence_id.clone();
    let verified_before_stop = engine.verify(&VerificationRequest {
        task_id: "task-installed-broker-stop-revalidate".into(),
        expected_result: "pencere".into(),
        actual_result: "model tamam dedi".into(),
        evidence_ids: vec![evidence_id.clone()],
        rules: vec![VerificationRule::GuiState {
            expected_window: focused.clone(),
        }],
    });
    assert_eq!(
        verified_before_stop.status,
        VerificationStatus::Verified,
        "broker çalışırken collect edilen kanıt doğrulanmalı: {}",
        verified_before_stop.reason
    );
    assert!(verified_before_stop.verified_success);

    let stop = std::process::Command::new("systemctl")
        .args(["--user", "stop", "maraton-gui-portal-broker.service"])
        .status()
        .expect("broker servisi durdurulamadı");
    assert!(stop.success(), "broker servisi durdurulamadı");
    let _restore = InstalledBrokerRestore;

    let collector_uid = std::env::var("MARATON_GUI_COLLECTOR_UID")
        .ok()
        .and_then(|raw| raw.parse().ok());
    GuiCollectorClient::new(collector_socket, collector_uid)
        .health()
        .expect("broker kapandıktan sonra collector çalışmaya devam etmeli");
    let broker_err = GuiPortalBrokerClient::new(socket.clone(), Some(current_uid()))
        .health()
        .expect_err("kapanmış kurulu broker health yanıtı vermemeli");
    let broker_err_text = broker_err.to_string();
    assert!(
        broker_err_text.contains("bağlanamadı") || broker_err_text.contains("portal broker"),
        "başarısızlık broker health erişilememesinden gelmeli: {broker_err_text}"
    );

    let after_stop = engine.verify(&VerificationRequest {
        task_id: "task-installed-broker-stop-revalidate".into(),
        expected_result: "pencere".into(),
        actual_result: "model tamam dedi".into(),
        evidence_ids: vec![evidence_id],
        rules: vec![VerificationRule::GuiState {
            expected_window: focused,
        }],
    });
    assert_ne!(
        after_stop.status,
        VerificationStatus::Verified,
        "broker kapandıktan sonra eski GUI kanıtı Verified olmamalı: {}",
        after_stop.reason
    );
    assert!(!after_stop.verified_success);
    assert!(
        after_stop.reason.contains("bağlanamadı")
            || after_stop.reason.contains("portal broker")
            || after_stop.reason.contains("kullanılamıyor")
            || after_stop.reason.contains("doğrulanmamış GUI collector kökeni"),
        "verify başarısızlığı broker health yokken oturum bağının yeniden kurulamamasından gelmeli: {}",
        after_stop.reason
    );
    assert_eq!(
        fs::read(&host_runtime).ok(),
        host_runtime_before,
        "test host gui-runtime.toml dosyasını değiştirmemeli"
    );
    let started = std::process::Command::new("systemctl")
        .args(["--user", "start", "maraton-gui-portal-broker.service"])
        .status()
        .expect("broker servisi yeniden başlatılamadı");
    assert!(started.success(), "broker servisi yeniden başlatılamadı");
    assert!(
        wait_for_installed_broker_socket(&socket),
        "broker yeniden başladıktan sonra socket oluşmalı"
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
