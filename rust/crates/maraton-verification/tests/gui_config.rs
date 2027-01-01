use maraton_verification::{
    load_gui_runtime_config, GuiRuntimeConfig, DEFAULT_GUI_COLLECTOR_SOCKET,
};
use std::fs;
use std::path::PathBuf;

fn temp_config(name: &str, body: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "maraton-gui-config-{name}-{}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    fs::create_dir_all(&dir).unwrap();
    let path = dir.join("maraton.toml");
    fs::write(&path, body).unwrap();
    path
}

#[test]
fn gui_runtime_config_reads_central_maraton_toml_defaults() {
    let config = load_gui_runtime_config(None).expect("merkezi GUI yapılandırması okunmalı");
    assert_eq!(
        config.collector_socket.as_deref(),
        Some(std::path::Path::new(DEFAULT_GUI_COLLECTOR_SOCKET))
    );
    assert!(config.observation_timeout_ms >= 1);
    assert_eq!(config.screenshot_byte_limit, 16 * 1024 * 1024);
}

#[test]
fn gui_runtime_config_does_not_guess_uids_when_omitted() {
    let path = temp_config(
        "no-uids",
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
fn gui_runtime_config_rejects_invalid_uid() {
    let path = temp_config(
        "bad-uid",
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
fn gui_runtime_config_env_overrides_are_explicit() {
    let path = temp_config(
        "env-override",
        r#"
[gui]
collector_socket = "/run/maraton-gui-collector/collector.sock"
observation_timeout_ms = 20000
screenshot_byte_limit = 16777216
"#,
    );
    std::env::set_var(
        "MARATON_GUI_COLLECTOR_SOCKET",
        "/tmp/maraton-gui-config-override.sock",
    );
    let config = load_gui_runtime_config(Some(&path)).expect("override okunmalı");
    std::env::remove_var("MARATON_GUI_COLLECTOR_SOCKET");
    assert_eq!(
        config.collector_socket.as_deref(),
        Some(std::path::Path::new(
            "/tmp/maraton-gui-config-override.sock"
        ))
    );
}

#[test]
fn gui_runtime_config_struct_is_public() {
    let _ = GuiRuntimeConfig {
        collector_socket: None,
        collector_uid: None,
        broker_socket: None,
        broker_uid: None,
        observation_timeout_ms: 20_000,
        screenshot_byte_limit: 16 * 1024 * 1024,
    };
}
