use maraton_verification::{
    load_gui_runtime_config, load_gui_runtime_config_layers, GuiRuntimeConfig, VerificationEngine,
    VerificationError, DEFAULT_GUI_COLLECTOR_SOCKET, MARATON_APP_CONFIG_ENV,
    MARATON_GUI_RUNTIME_CONFIG_ENV,
};
use std::fs;
use std::os::unix::fs::{symlink, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

static ENV_LOCK: Mutex<()> = Mutex::new(());

struct TempRoot(PathBuf);

impl TempRoot {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!(
            "maraton-gui-config-{name}-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(&dir).unwrap();
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o700)).unwrap();
        Self(dir)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempRoot {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

struct EnvRestoreGuard {
    previous: Vec<(&'static str, Option<std::ffi::OsString>)>,
}

impl EnvRestoreGuard {
    fn set(pairs: &[(&'static str, Option<&std::ffi::OsStr>)]) -> Self {
        let mut previous = Vec::with_capacity(pairs.len());
        for (name, value) in pairs {
            previous.push((*name, std::env::var_os(name)));
            match value {
                Some(value) => std::env::set_var(name, value),
                None => std::env::remove_var(name),
            }
        }
        Self { previous }
    }
}

impl Drop for EnvRestoreGuard {
    fn drop(&mut self) {
        for (name, previous) in self.previous.drain(..).rev() {
            match previous {
                Some(value) => std::env::set_var(name, value),
                None => std::env::remove_var(name),
            }
        }
    }
}

fn write_private(path: &Path, body: &str) {
    fs::write(path, body).unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(0o600)).unwrap();
}

fn write_inert_runtime(dir: &Path) -> PathBuf {
    let runtime = dir.join("gui-runtime.toml");
    write_private(&runtime, "[gui]\n");
    runtime
}

fn isolate_gui_override_env() -> EnvRestoreGuard {
    EnvRestoreGuard::set(&[
        (MARATON_APP_CONFIG_ENV, None),
        (MARATON_GUI_RUNTIME_CONFIG_ENV, None),
        ("MARATON_GUI_COLLECTOR_SOCKET", None),
        ("MARATON_GUI_COLLECTOR_UID", None),
        ("MARATON_GUI_PORTAL_BROKER_SOCKET", None),
        ("MARATON_GUI_PORTAL_BROKER_UID", None),
    ])
}

#[test]
fn tracked_maraton_toml_has_no_host_uids() {
    let repo_root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../..");
    let raw = fs::read_to_string(repo_root.join("config/maraton.toml")).unwrap();
    let parsed: toml::Value = toml::from_str(&raw).unwrap();
    let gui = parsed.get("gui").expect("[gui] bölümü bulunmalı");
    assert!(
        gui.get("collector_uid").is_none(),
        "tracked config/maraton.toml içinde collector_uid olmamalı"
    );
    assert!(
        gui.get("broker_uid").is_none(),
        "tracked config/maraton.toml içinde broker_uid olmamalı"
    );
}

#[test]
fn gui_runtime_config_reads_central_maraton_toml_defaults() {
    let _guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let _env = isolate_gui_override_env();
    let repo_root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../..");
    let app = repo_root.join("config/maraton.toml");
    let config = load_gui_runtime_config(Some(&app)).expect("merkezi GUI yapılandırması okunmalı");
    assert_eq!(
        config.collector_socket.as_deref(),
        Some(std::path::Path::new(DEFAULT_GUI_COLLECTOR_SOCKET))
    );
    assert!(config.collector_uid.is_none());
    assert!(config.broker_uid.is_none());
    assert!(config.observation_timeout_ms >= 1);
    assert_eq!(config.screenshot_byte_limit, 16 * 1024 * 1024);
}

#[test]
fn gui_runtime_config_does_not_guess_uids_when_omitted() {
    let _guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let _env = isolate_gui_override_env();
    let dir = TempRoot::new("no-uids");
    let path = dir.path().join("maraton.toml");
    write_private(
        &path,
        r#"
[gui]
collector_socket = "/run/maraton-gui-collector/collector.sock"
observation_timeout_ms = 20000
screenshot_byte_limit = 16777216
"#,
    );
    let config = load_gui_runtime_config(Some(&path)).expect("UID'siz yapılandırma okunmalı");
    assert!(
        config.collector_uid.is_none(),
        "collector UID tahmin edilmemeli"
    );
    assert!(config.broker_uid.is_none(), "broker UID tahmin edilmemeli");
}

#[test]
fn gui_runtime_config_layers_apply_precedence() {
    let _guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let dir = TempRoot::new("layers");
    let app = dir.path().join("maraton.toml");
    let runtime = dir.path().join("gui-runtime.toml");
    write_private(
        &app,
        r#"
[gui]
collector_socket = "/run/base.sock"
observation_timeout_ms = 15000
screenshot_byte_limit = 16777216
"#,
    );
    write_private(
        &runtime,
        r#"
[gui]
collector_socket = "/run/host-collector.sock"
collector_uid = 994
broker_socket = "/run/user/1000/broker.sock"
broker_uid = 1000
observation_timeout_ms = 25000
"#,
    );
    let _env = isolate_gui_override_env();
    let layered = load_gui_runtime_config_layers(Some(&app), Some(&runtime)).unwrap();
    assert_eq!(
        layered.collector_socket.as_deref(),
        Some(std::path::Path::new("/run/host-collector.sock"))
    );
    assert_eq!(layered.collector_uid, Some(994));
    assert_eq!(
        layered.broker_socket.as_deref(),
        Some(std::path::Path::new("/run/user/1000/broker.sock"))
    );
    assert_eq!(layered.broker_uid, Some(1000));
    assert_eq!(layered.observation_timeout_ms, 25000);
    assert_eq!(layered.screenshot_byte_limit, 16777216);

    // Env overrides win over runtime config.
    let _override = EnvRestoreGuard::set(&[(
        "MARATON_GUI_COLLECTOR_SOCKET",
        Some(std::ffi::OsStr::new("/tmp/env-override.sock")),
    )]);
    let overridden = load_gui_runtime_config_layers(Some(&app), Some(&runtime)).unwrap();
    assert_eq!(
        overridden.collector_socket.as_deref(),
        Some(std::path::Path::new("/tmp/env-override.sock"))
    );
}

#[test]
fn gui_runtime_config_rejects_invalid_uid() {
    let _guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let _env = isolate_gui_override_env();
    let dir = TempRoot::new("bad-uid");
    let path = dir.path().join("maraton.toml");
    write_private(
        &path,
        r#"
[runtime]
host_control = "disabled"
external_agents = "disabled"

[gui]
collector_socket = "/run/maraton-gui-collector/collector.sock"
collector_uid = "not-a-uid"
observation_timeout_ms = 20000
screenshot_byte_limit = 16777216
"#,
    );
    let err = load_gui_runtime_config(Some(&path)).unwrap_err();
    assert!(
        err.to_string().contains("UID") || err.to_string().contains("uid"),
        "geçersiz collector UID açık hata vermeli: {err}"
    );
}

#[test]
fn gui_runtime_config_rejects_permissive_mode_and_symlink() {
    let _guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let _env = isolate_gui_override_env();
    let dir = TempRoot::new("perms");
    let app = dir.path().join("maraton.toml");
    let runtime = dir.path().join("gui-runtime.toml");
    write_private(
        &app,
        "[gui]\nobservation_timeout_ms = 20000\nscreenshot_byte_limit = 16777216\n",
    );
    fs::write(&runtime, "[gui]\ncollector_uid = 994\nbroker_uid = 1000\n").unwrap();
    fs::set_permissions(&runtime, fs::Permissions::from_mode(0o644)).unwrap();
    let err = load_gui_runtime_config_layers(Some(&app), Some(&runtime)).unwrap_err();
    assert!(matches!(err, VerificationError::Security(_)));

    let target = dir.path().join("real.toml");
    write_private(&target, "[gui]\ncollector_uid = 994\n");
    let link = dir.path().join("link.toml");
    symlink(&target, &link).unwrap();
    let err = load_gui_runtime_config_layers(Some(&app), Some(&link)).unwrap_err();
    assert!(matches!(err, VerificationError::Security(_)));
}

#[test]
fn explicit_runtime_config_override_missing_fails_closed() {
    let _guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let dir = TempRoot::new("missing-override");
    let app = dir.path().join("maraton.toml");
    let missing = dir.path().join("does-not-exist.toml");
    write_private(&app, "[gui]\nobservation_timeout_ms = 20000\n");
    let _cleared = isolate_gui_override_env();
    let _env = EnvRestoreGuard::set(&[(MARATON_GUI_RUNTIME_CONFIG_ENV, Some(missing.as_os_str()))]);
    let result = load_gui_runtime_config_layers(Some(&app), Some(&missing));
    assert!(result.is_err());
}

#[test]
fn production_collect_gui_fails_closed_when_uids_missing() {
    let _guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let dir = TempRoot::new("prod-missing-uids");
    fs::create_dir_all(dir.path().join("workspace")).unwrap();
    fs::create_dir_all(dir.path().join("config")).unwrap();
    write_private(
        &dir.path().join("config/maraton.toml"),
        r#"
[gui]
collector_socket = "/run/maraton-gui-collector/collector.sock"
broker_socket = "/run/user/1000/maraton-portal-broker/broker.sock"
observation_timeout_ms = 20000
screenshot_byte_limit = 16777216
"#,
    );
    let runtime_missing = dir.path().join("nonexistent-runtime.toml");
    {
        let _env = EnvRestoreGuard::set(&[
            (
                MARATON_GUI_RUNTIME_CONFIG_ENV,
                Some(runtime_missing.as_os_str()),
            ),
            ("MARATON_GUI_COLLECTOR_UID", None),
            ("MARATON_GUI_PORTAL_BROKER_UID", None),
        ]);
        let opened = VerificationEngine::open_production_with_file_scope(
            dir.path(),
            &dir.path().join("workspace"),
        );
        assert!(
            opened.is_err(),
            "açık MARATON_GUI_RUNTIME_CONFIG yokken fail-closed olmalı"
        );
    }

    // Without explicit runtime override, empty portable defaults + absent UIDs still fail closed at collect_gui.
    let mut engine = VerificationEngine::open(dir.path()).unwrap();
    let cfg = GuiRuntimeConfig {
        collector_socket: Some(PathBuf::from("/run/maraton-gui-collector/collector.sock")),
        collector_uid: None,
        broker_socket: Some(PathBuf::from(
            "/run/user/1000/maraton-portal-broker/broker.sock",
        )),
        broker_uid: Some(1000),
        observation_timeout_ms: 20_000,
        screenshot_byte_limit: 16 * 1024 * 1024,
    };
    engine.apply_gui_runtime_config(&cfg).unwrap();
    let err = engine.collect_gui("task-no-collector-uid").unwrap_err();
    assert!(matches!(err, VerificationError::Security(_)));

    let cfg_no_broker_uid = GuiRuntimeConfig {
        collector_uid: Some(994),
        broker_uid: None,
        ..cfg
    };
    engine.apply_gui_runtime_config(&cfg_no_broker_uid).unwrap();
    let err = engine.collect_gui("task-no-broker-uid").unwrap_err();
    assert!(matches!(err, VerificationError::Security(_)));
}

#[test]
fn maraton_app_config_overrides_project_config() {
    let _guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let dir = TempRoot::new("app-override");
    fs::create_dir_all(dir.path().join("workspace")).unwrap();
    fs::create_dir_all(dir.path().join("config")).unwrap();
    write_private(
        &dir.path().join("config/maraton.toml"),
        r#"
[gui]
collector_socket = "/tmp/project-should-not-load.sock"
observation_timeout_ms = 0
screenshot_byte_limit = 16777216
"#,
    );
    let override_path = dir.path().join("override.toml");
    write_private(
        &override_path,
        r#"
[gui]
collector_socket = "/tmp/override-must-load.sock"
broker_socket = "/tmp/override-broker.sock"
observation_timeout_ms = 20000
screenshot_byte_limit = 16777216
"#,
    );
    let runtime = dir.path().join("inert-runtime.toml");
    write_private(
        &runtime,
        r#"
[gui]
collector_uid = 994
broker_uid = 1000
"#,
    );
    let _env = EnvRestoreGuard::set(&[
        (MARATON_APP_CONFIG_ENV, Some(override_path.as_os_str())),
        (MARATON_GUI_RUNTIME_CONFIG_ENV, Some(runtime.as_os_str())),
        ("MARATON_GUI_COLLECTOR_SOCKET", None),
        ("MARATON_GUI_PORTAL_BROKER_SOCKET", None),
    ]);
    let opened = VerificationEngine::open_production_with_file_scope(
        dir.path(),
        &dir.path().join("workspace"),
    );
    let mut engine = opened.expect("MARATON_APP_CONFIG proje config'inden öncelikli olmalı");
    let err = engine.collect_gui("task-override-socket").unwrap_err();
    let text = err.to_string();
    assert!(
        text.contains("/tmp/override-broker.sock") || text.contains("override-broker"),
        "override broker socket kullanılmalı: {text}"
    );
    assert!(
        !text.contains("project-should-not-load"),
        "proje config socket'i yüklenmemeli: {text}"
    );
}

#[test]
fn project_config_loads_when_maraton_app_config_absent() {
    let _guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let dir = TempRoot::new("project-config");
    fs::create_dir_all(dir.path().join("workspace")).unwrap();
    fs::create_dir_all(dir.path().join("config")).unwrap();
    write_private(
        &dir.path().join("config/maraton.toml"),
        r#"
[gui]
collector_socket = "/tmp/project-must-load.sock"
broker_socket = "/tmp/project-broker.sock"
observation_timeout_ms = 20000
screenshot_byte_limit = 16777216
"#,
    );
    let runtime = write_inert_runtime(dir.path());
    write_private(
        &runtime,
        r#"
[gui]
collector_uid = 994
broker_uid = 1000
"#,
    );
    let _env = EnvRestoreGuard::set(&[
        (MARATON_APP_CONFIG_ENV, None),
        (MARATON_GUI_RUNTIME_CONFIG_ENV, Some(runtime.as_os_str())),
        ("MARATON_GUI_COLLECTOR_SOCKET", None),
        ("MARATON_GUI_PORTAL_BROKER_SOCKET", None),
    ]);
    let opened = VerificationEngine::open_production_with_file_scope(
        dir.path(),
        &dir.path().join("workspace"),
    );
    let mut engine = opened.expect("override yokken proje config'i yüklenmeli");
    let err = engine.collect_gui("task-project-socket").unwrap_err();
    let text = err.to_string();
    assert!(
        text.contains("/tmp/project-broker.sock") || text.contains("project-broker"),
        "proje broker socket kullanılmalı: {text}"
    );
}

#[test]
fn missing_explicit_maraton_app_config_fails_closed() {
    let _guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let dir = TempRoot::new("missing-app-override");
    fs::create_dir_all(dir.path().join("workspace")).unwrap();
    fs::create_dir_all(dir.path().join("config")).unwrap();
    write_private(
        &dir.path().join("config/maraton.toml"),
        r#"
[gui]
collector_socket = "/tmp/project-fallback.sock"
observation_timeout_ms = 20000
screenshot_byte_limit = 16777216
"#,
    );
    let runtime = write_inert_runtime(dir.path());
    let missing = dir.path().join("does-not-exist-app.toml");
    let _env = EnvRestoreGuard::set(&[
        (MARATON_APP_CONFIG_ENV, Some(missing.as_os_str())),
        (MARATON_GUI_RUNTIME_CONFIG_ENV, Some(runtime.as_os_str())),
    ]);
    let opened = VerificationEngine::open_production_with_file_scope(
        dir.path(),
        &dir.path().join("workspace"),
    );
    assert!(
        opened.is_err(),
        "açık MARATON_APP_CONFIG dosyası yokken sessiz fallback olmamalı"
    );
}

#[test]
fn broken_explicit_maraton_app_config_fails_closed() {
    let _guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let dir = TempRoot::new("broken-app-override");
    fs::create_dir_all(dir.path().join("workspace")).unwrap();
    fs::create_dir_all(dir.path().join("config")).unwrap();
    write_private(
        &dir.path().join("config/maraton.toml"),
        r#"
[gui]
collector_socket = "/tmp/project-fallback.sock"
observation_timeout_ms = 20000
screenshot_byte_limit = 16777216
"#,
    );
    let runtime = write_inert_runtime(dir.path());
    let broken = dir.path().join("broken-app.toml");
    write_private(&broken, "this is not toml [\n");
    let _env = EnvRestoreGuard::set(&[
        (MARATON_APP_CONFIG_ENV, Some(broken.as_os_str())),
        (MARATON_GUI_RUNTIME_CONFIG_ENV, Some(runtime.as_os_str())),
    ]);
    let opened = VerificationEngine::open_production_with_file_scope(
        dir.path(),
        &dir.path().join("workspace"),
    );
    assert!(
        opened.is_err(),
        "bozuk MARATON_APP_CONFIG başka dosyaya düşmemeli"
    );
}

#[test]
fn missing_project_config_uses_compiled_default_resolution() {
    let _guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let dir = TempRoot::new("no-project-config");
    fs::create_dir_all(dir.path().join("workspace")).unwrap();
    assert!(
        !dir.path().join("config").join("maraton.toml").is_file(),
        "geçici root içinde proje config olmamalı"
    );
    let runtime = write_inert_runtime(dir.path());
    write_private(
        &runtime,
        r#"
[gui]
collector_uid = 994
broker_uid = 1000
"#,
    );
    let expected_broker = dir.path().join("maraton-portal-broker").join("broker.sock");
    let previous_runtime_dir = std::env::var_os("XDG_RUNTIME_DIR");
    let installed_broker = previous_runtime_dir.as_ref().map(|runtime_dir| {
        PathBuf::from(runtime_dir)
            .join("maraton-portal-broker")
            .join("broker.sock")
    });
    assert!(
        !expected_broker.exists(),
        "geçici varsayılan broker socket oluşmamalı: {}",
        expected_broker.display()
    );

    let _env = EnvRestoreGuard::set(&[
        (MARATON_APP_CONFIG_ENV, None),
        (MARATON_GUI_RUNTIME_CONFIG_ENV, Some(runtime.as_os_str())),
        ("XDG_RUNTIME_DIR", Some(dir.path().as_os_str())),
        ("MARATON_GUI_COLLECTOR_SOCKET", None),
        ("MARATON_GUI_COLLECTOR_UID", None),
        ("MARATON_GUI_PORTAL_BROKER_SOCKET", None),
        ("MARATON_GUI_PORTAL_BROKER_UID", None),
    ]);
    assert_eq!(
        std::env::var_os(MARATON_GUI_RUNTIME_CONFIG_ENV).as_deref(),
        Some(runtime.as_os_str()),
        "runtime config override test süresince korunmalı"
    );
    assert_eq!(
        std::env::var_os("XDG_RUNTIME_DIR").as_deref(),
        Some(dir.path().as_os_str()),
        "XDG_RUNTIME_DIR test süresince geçici dizinde kalmalı"
    );

    let layered = load_gui_runtime_config_layers(None, Some(&runtime))
        .expect("proje config yokken katmanlı çözümleme başarılı olmalı");
    assert_eq!(
        layered.broker_socket.as_deref(),
        Some(expected_broker.as_path()),
        "broker socket derlenmiş XDG_RUNTIME_DIR varsayılanından gelmeli"
    );
    assert_eq!(
        layered.collector_socket.as_deref(),
        Some(std::path::Path::new(DEFAULT_GUI_COLLECTOR_SOCKET)),
        "collector socket derlenmiş varsayılan yolda kalmalı"
    );
    assert_eq!(layered.collector_uid, Some(994));
    assert_eq!(layered.broker_uid, Some(1000));

    let opened = VerificationEngine::open_production_with_file_scope(
        dir.path(),
        &dir.path().join("workspace"),
    );
    let mut engine = opened.expect("proje config yokken derlenmiş/default çözümleme korunmalı");
    let err = engine.collect_gui("task-compiled-default").unwrap_err();
    let text = err.to_string();
    assert!(
        !text.contains("GUI yapılandırması okunamadı"),
        "eksik proje config derlenmiş varsayılanı kırmamalı: {text}"
    );
    assert!(
        text.contains(&expected_broker.display().to_string()),
        "collect derlenmiş varsayılan broker yolunu kullanmalı: {text}"
    );
    if let Some(installed_broker) = installed_broker.as_ref() {
        assert!(
            !text.contains(&installed_broker.display().to_string()),
            "test kurulu broker'a bağlanmamalı: {text}"
        );
    }
    assert!(
        !dir.path().join("evidence").join("gui").exists(),
        "varsayılan broker yokken yerel evidence/gui oluşmamalı: {text}"
    );
}

#[test]
fn runtime_config_overrides_app_config_and_env_overrides_runtime() {
    let _guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let dir = TempRoot::new("layer-precedence");
    fs::create_dir_all(dir.path().join("workspace")).unwrap();
    fs::create_dir_all(dir.path().join("config")).unwrap();
    let override_path = dir.path().join("override.toml");
    write_private(
        &dir.path().join("config/maraton.toml"),
        r#"
[gui]
collector_socket = "/tmp/project-layer.sock"
observation_timeout_ms = 15000
screenshot_byte_limit = 16777216
"#,
    );
    write_private(
        &override_path,
        r#"
[gui]
collector_socket = "/tmp/app-layer.sock"
broker_socket = "/tmp/app-layer-broker.sock"
observation_timeout_ms = 16000
screenshot_byte_limit = 16777216
"#,
    );
    let runtime = dir.path().join("runtime-layer.toml");
    write_private(
        &runtime,
        r#"
[gui]
collector_socket = "/tmp/runtime-layer.sock"
broker_socket = "/tmp/runtime-layer-broker.sock"
collector_uid = 994
broker_uid = 1000
observation_timeout_ms = 25000
"#,
    );
    {
        let _env = EnvRestoreGuard::set(&[
            (MARATON_APP_CONFIG_ENV, Some(override_path.as_os_str())),
            (MARATON_GUI_RUNTIME_CONFIG_ENV, Some(runtime.as_os_str())),
            ("MARATON_GUI_PORTAL_BROKER_SOCKET", None),
            ("MARATON_GUI_COLLECTOR_SOCKET", None),
        ]);
        let opened = VerificationEngine::open_production_with_file_scope(
            dir.path(),
            &dir.path().join("workspace"),
        );
        let mut engine = opened.expect("katmanlı üretim config yüklenmeli");
        let runtime_err = engine.collect_gui("task-runtime-layer").unwrap_err();
        let runtime_text = runtime_err.to_string();
        assert!(
            runtime_text.contains("/tmp/runtime-layer-broker.sock")
                || runtime_text.contains("runtime-layer-broker"),
            "runtime config app config üzerine yazmalı: {runtime_text}"
        );
    }

    let _env = EnvRestoreGuard::set(&[
        (MARATON_APP_CONFIG_ENV, Some(override_path.as_os_str())),
        (MARATON_GUI_RUNTIME_CONFIG_ENV, Some(runtime.as_os_str())),
        (
            "MARATON_GUI_PORTAL_BROKER_SOCKET",
            Some(std::ffi::OsStr::new("/tmp/env-layer-broker.sock")),
        ),
        ("MARATON_GUI_COLLECTOR_SOCKET", None),
    ]);
    let reopened = VerificationEngine::open_production_with_file_scope(
        dir.path(),
        &dir.path().join("workspace"),
    );
    let mut engine = reopened.expect("env override ile yeniden açılmalı");
    let env_err = engine.collect_gui("task-env-layer").unwrap_err();
    let env_text = env_err.to_string();
    assert!(
        env_text.contains("/tmp/env-layer-broker.sock") || env_text.contains("env-layer-broker"),
        "ortam değişkeni runtime config üzerine yazmalı: {env_text}"
    );
}
