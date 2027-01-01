use maraton_verification::{
    load_gui_runtime_config, load_gui_runtime_config_layers, GuiRuntimeConfig, VerificationEngine,
    VerificationError, DEFAULT_GUI_COLLECTOR_SOCKET, MARATON_GUI_RUNTIME_CONFIG_ENV,
};
use std::fs;
use std::os::unix::fs::{symlink, PermissionsExt};
use std::path::PathBuf;
use std::sync::Mutex;

static ENV_LOCK: Mutex<()> = Mutex::new(());

fn temp_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "maraton-gui-config-{name}-{}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    fs::create_dir_all(&dir).unwrap();
    fs::set_permissions(&dir, fs::Permissions::from_mode(0o700)).unwrap();
    dir
}

fn write_private(path: &PathBuf, body: &str) {
    fs::write(path, body).unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(0o600)).unwrap();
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
    std::env::remove_var(MARATON_GUI_RUNTIME_CONFIG_ENV);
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
    let dir = temp_dir("no-uids");
    let path = dir.join("maraton.toml");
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
    let dir = temp_dir("layers");
    let app = dir.join("maraton.toml");
    let runtime = dir.join("gui-runtime.toml");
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
    std::env::remove_var("MARATON_GUI_COLLECTOR_SOCKET");
    std::env::remove_var("MARATON_GUI_COLLECTOR_UID");
    std::env::remove_var("MARATON_GUI_PORTAL_BROKER_SOCKET");
    std::env::remove_var("MARATON_GUI_PORTAL_BROKER_UID");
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
    std::env::set_var("MARATON_GUI_COLLECTOR_SOCKET", "/tmp/env-override.sock");
    let overridden = load_gui_runtime_config_layers(Some(&app), Some(&runtime)).unwrap();
    std::env::remove_var("MARATON_GUI_COLLECTOR_SOCKET");
    assert_eq!(
        overridden.collector_socket.as_deref(),
        Some(std::path::Path::new("/tmp/env-override.sock"))
    );
}

#[test]
fn gui_runtime_config_rejects_invalid_uid() {
    let _guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let dir = temp_dir("bad-uid");
    let path = dir.join("maraton.toml");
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
    let dir = temp_dir("perms");
    let app = dir.join("maraton.toml");
    let runtime = dir.join("gui-runtime.toml");
    write_private(
        &app,
        "[gui]\nobservation_timeout_ms = 20000\nscreenshot_byte_limit = 16777216\n",
    );
    fs::write(&runtime, "[gui]\ncollector_uid = 994\nbroker_uid = 1000\n").unwrap();
    fs::set_permissions(&runtime, fs::Permissions::from_mode(0o644)).unwrap();
    let err = load_gui_runtime_config_layers(Some(&app), Some(&runtime)).unwrap_err();
    assert!(matches!(err, VerificationError::Security(_)));

    let target = dir.join("real.toml");
    write_private(&target, "[gui]\ncollector_uid = 994\n");
    let link = dir.join("link.toml");
    symlink(&target, &link).unwrap();
    let err = load_gui_runtime_config_layers(Some(&app), Some(&link)).unwrap_err();
    assert!(matches!(err, VerificationError::Security(_)));
}

#[test]
fn explicit_runtime_config_override_missing_fails_closed() {
    let _guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let dir = temp_dir("missing-override");
    let app = dir.join("maraton.toml");
    let missing = dir.join("does-not-exist.toml");
    write_private(&app, "[gui]\nobservation_timeout_ms = 20000\n");
    std::env::set_var(MARATON_GUI_RUNTIME_CONFIG_ENV, &missing);
    let result = load_gui_runtime_config_layers(Some(&app), Some(&missing));
    std::env::remove_var(MARATON_GUI_RUNTIME_CONFIG_ENV);
    assert!(result.is_err());
}

#[test]
fn production_collect_gui_fails_closed_when_uids_missing() {
    let _guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let dir = temp_dir("prod-missing-uids");
    fs::create_dir_all(dir.join("workspace")).unwrap();
    fs::create_dir_all(dir.join("config")).unwrap();
    write_private(
        &dir.join("config/maraton.toml"),
        r#"
[gui]
collector_socket = "/run/maraton-gui-collector/collector.sock"
broker_socket = "/run/user/1000/maraton-portal-broker/broker.sock"
observation_timeout_ms = 20000
screenshot_byte_limit = 16777216
"#,
    );
    let runtime_missing = dir.join("nonexistent-runtime.toml");
    std::env::set_var(MARATON_GUI_RUNTIME_CONFIG_ENV, &runtime_missing);
    std::env::remove_var("MARATON_GUI_COLLECTOR_UID");
    std::env::remove_var("MARATON_GUI_PORTAL_BROKER_UID");
    let opened = VerificationEngine::open_production_with_file_scope(&dir, &dir.join("workspace"));
    std::env::remove_var(MARATON_GUI_RUNTIME_CONFIG_ENV);
    assert!(
        opened.is_err(),
        "açık MARATON_GUI_RUNTIME_CONFIG yokken fail-closed olmalı"
    );

    // Without explicit runtime override, empty portable defaults + absent UIDs still fail closed at collect_gui.
    let mut engine = VerificationEngine::open(&dir).unwrap();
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
