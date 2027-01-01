use maraton_verification::{
    load_gui_runtime_config, load_gui_runtime_config_layers, GuiRuntimeConfig, VerificationEngine,
    VerificationError, DEFAULT_GUI_COLLECTOR_SOCKET, MARATON_APP_CONFIG_ENV,
    MARATON_GUI_RUNTIME_CONFIG_ENV,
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

fn restore_env(name: &str, previous: Option<std::ffi::OsString>) {
    match previous {
        Some(value) => std::env::set_var(name, value),
        None => std::env::remove_var(name),
    }
}

fn write_inert_runtime(dir: &std::path::Path) -> PathBuf {
    let runtime = dir.join("gui-runtime.toml");
    write_private(&runtime, "[gui]\n");
    runtime
}

#[test]
fn maraton_app_config_overrides_project_config() {
    let _guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let dir = temp_dir("app-override");
    fs::create_dir_all(dir.join("workspace")).unwrap();
    fs::create_dir_all(dir.join("config")).unwrap();
    write_private(
        &dir.join("config/maraton.toml"),
        r#"
[gui]
collector_socket = "/tmp/project-should-not-load.sock"
observation_timeout_ms = 0
screenshot_byte_limit = 16777216
"#,
    );
    let override_path = dir.join("override.toml");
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
    let runtime = dir.join("inert-runtime.toml");
    write_private(
        &runtime,
        r#"
[gui]
collector_uid = 994
broker_uid = 1000
"#,
    );
    let previous_app = std::env::var_os(MARATON_APP_CONFIG_ENV);
    let previous_runtime = std::env::var_os(MARATON_GUI_RUNTIME_CONFIG_ENV);
    std::env::set_var(MARATON_APP_CONFIG_ENV, &override_path);
    std::env::set_var(MARATON_GUI_RUNTIME_CONFIG_ENV, &runtime);
    let opened = VerificationEngine::open_production_with_file_scope(&dir, &dir.join("workspace"));
    restore_env(MARATON_APP_CONFIG_ENV, previous_app);
    restore_env(MARATON_GUI_RUNTIME_CONFIG_ENV, previous_runtime);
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
    let dir = temp_dir("project-config");
    fs::create_dir_all(dir.join("workspace")).unwrap();
    fs::create_dir_all(dir.join("config")).unwrap();
    write_private(
        &dir.join("config/maraton.toml"),
        r#"
[gui]
collector_socket = "/tmp/project-must-load.sock"
broker_socket = "/tmp/project-broker.sock"
observation_timeout_ms = 20000
screenshot_byte_limit = 16777216
"#,
    );
    let runtime = write_inert_runtime(&dir);
    write_private(
        &runtime,
        r#"
[gui]
collector_uid = 994
broker_uid = 1000
"#,
    );
    let previous_app = std::env::var_os(MARATON_APP_CONFIG_ENV);
    let previous_runtime = std::env::var_os(MARATON_GUI_RUNTIME_CONFIG_ENV);
    std::env::remove_var(MARATON_APP_CONFIG_ENV);
    std::env::set_var(MARATON_GUI_RUNTIME_CONFIG_ENV, &runtime);
    let opened = VerificationEngine::open_production_with_file_scope(&dir, &dir.join("workspace"));
    restore_env(MARATON_APP_CONFIG_ENV, previous_app);
    restore_env(MARATON_GUI_RUNTIME_CONFIG_ENV, previous_runtime);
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
    let dir = temp_dir("missing-app-override");
    fs::create_dir_all(dir.join("workspace")).unwrap();
    fs::create_dir_all(dir.join("config")).unwrap();
    write_private(
        &dir.join("config/maraton.toml"),
        r#"
[gui]
collector_socket = "/tmp/project-fallback.sock"
observation_timeout_ms = 20000
screenshot_byte_limit = 16777216
"#,
    );
    let runtime = write_inert_runtime(&dir);
    let missing = dir.join("does-not-exist-app.toml");
    let previous_app = std::env::var_os(MARATON_APP_CONFIG_ENV);
    let previous_runtime = std::env::var_os(MARATON_GUI_RUNTIME_CONFIG_ENV);
    std::env::set_var(MARATON_APP_CONFIG_ENV, &missing);
    std::env::set_var(MARATON_GUI_RUNTIME_CONFIG_ENV, &runtime);
    let opened = VerificationEngine::open_production_with_file_scope(&dir, &dir.join("workspace"));
    restore_env(MARATON_APP_CONFIG_ENV, previous_app);
    restore_env(MARATON_GUI_RUNTIME_CONFIG_ENV, previous_runtime);
    assert!(
        opened.is_err(),
        "açık MARATON_APP_CONFIG dosyası yokken sessiz fallback olmamalı"
    );
}

#[test]
fn broken_explicit_maraton_app_config_fails_closed() {
    let _guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let dir = temp_dir("broken-app-override");
    fs::create_dir_all(dir.join("workspace")).unwrap();
    fs::create_dir_all(dir.join("config")).unwrap();
    write_private(
        &dir.join("config/maraton.toml"),
        r#"
[gui]
collector_socket = "/tmp/project-fallback.sock"
observation_timeout_ms = 20000
screenshot_byte_limit = 16777216
"#,
    );
    let runtime = write_inert_runtime(&dir);
    let broken = dir.join("broken-app.toml");
    write_private(&broken, "this is not toml [\n");
    let previous_app = std::env::var_os(MARATON_APP_CONFIG_ENV);
    let previous_runtime = std::env::var_os(MARATON_GUI_RUNTIME_CONFIG_ENV);
    std::env::set_var(MARATON_APP_CONFIG_ENV, &broken);
    std::env::set_var(MARATON_GUI_RUNTIME_CONFIG_ENV, &runtime);
    let opened = VerificationEngine::open_production_with_file_scope(&dir, &dir.join("workspace"));
    restore_env(MARATON_APP_CONFIG_ENV, previous_app);
    restore_env(MARATON_GUI_RUNTIME_CONFIG_ENV, previous_runtime);
    assert!(
        opened.is_err(),
        "bozuk MARATON_APP_CONFIG başka dosyaya düşmemeli"
    );
}

#[test]
fn missing_project_config_uses_compiled_default_resolution() {
    let _guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let dir = temp_dir("no-project-config");
    fs::create_dir_all(dir.join("workspace")).unwrap();
    let runtime = write_inert_runtime(&dir);
    write_private(
        &runtime,
        r#"
[gui]
collector_uid = 994
broker_uid = 1000
"#,
    );
    let previous_app = std::env::var_os(MARATON_APP_CONFIG_ENV);
    let previous_runtime = std::env::var_os(MARATON_GUI_RUNTIME_CONFIG_ENV);
    std::env::remove_var(MARATON_APP_CONFIG_ENV);
    std::env::set_var(MARATON_GUI_RUNTIME_CONFIG_ENV, &runtime);
    let opened = VerificationEngine::open_production_with_file_scope(&dir, &dir.join("workspace"));
    restore_env(MARATON_APP_CONFIG_ENV, previous_app);
    restore_env(MARATON_GUI_RUNTIME_CONFIG_ENV, previous_runtime);
    let mut engine = opened.expect("proje config yokken derlenmiş/default çözümleme korunmalı");
    let err = engine.collect_gui("task-compiled-default").unwrap_err();
    let text = err.to_string();
    assert!(
        !text.contains("GUI yapılandırması okunamadı"),
        "eksik proje config derlenmiş varsayılanı kırmamalı: {text}"
    );
}

#[test]
fn runtime_config_overrides_app_config_and_env_overrides_runtime() {
    let _guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let dir = temp_dir("layer-precedence");
    fs::create_dir_all(dir.join("workspace")).unwrap();
    fs::create_dir_all(dir.join("config")).unwrap();
    let override_path = dir.join("override.toml");
    write_private(
        &dir.join("config/maraton.toml"),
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
    let runtime = dir.join("runtime-layer.toml");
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
    let previous_app = std::env::var_os(MARATON_APP_CONFIG_ENV);
    let previous_runtime = std::env::var_os(MARATON_GUI_RUNTIME_CONFIG_ENV);
    let previous_broker = std::env::var_os("MARATON_GUI_PORTAL_BROKER_SOCKET");
    std::env::set_var(MARATON_APP_CONFIG_ENV, &override_path);
    std::env::set_var(MARATON_GUI_RUNTIME_CONFIG_ENV, &runtime);
    std::env::remove_var("MARATON_GUI_PORTAL_BROKER_SOCKET");
    let opened = VerificationEngine::open_production_with_file_scope(&dir, &dir.join("workspace"));
    let mut engine = opened.expect("katmanlı üretim config yüklenmeli");
    let runtime_err = engine.collect_gui("task-runtime-layer").unwrap_err();
    let runtime_text = runtime_err.to_string();
    assert!(
        runtime_text.contains("/tmp/runtime-layer-broker.sock")
            || runtime_text.contains("runtime-layer-broker"),
        "runtime config app config üzerine yazmalı: {runtime_text}"
    );

    std::env::set_var(
        "MARATON_GUI_PORTAL_BROKER_SOCKET",
        "/tmp/env-layer-broker.sock",
    );
    let reopened =
        VerificationEngine::open_production_with_file_scope(&dir, &dir.join("workspace"));
    restore_env(MARATON_APP_CONFIG_ENV, previous_app);
    restore_env(MARATON_GUI_RUNTIME_CONFIG_ENV, previous_runtime);
    restore_env("MARATON_GUI_PORTAL_BROKER_SOCKET", previous_broker);
    let mut engine = reopened.expect("env override ile yeniden açılmalı");
    let env_err = engine.collect_gui("task-env-layer").unwrap_err();
    let env_text = env_err.to_string();
    assert!(
        env_text.contains("/tmp/env-layer-broker.sock") || env_text.contains("env-layer-broker"),
        "ortam değişkeni runtime config üzerine yazmalı: {env_text}"
    );
}
