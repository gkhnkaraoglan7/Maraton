use maraton_model::{default_models_path, load_model_config, ModelError};

fn load_with_base_url(base_url: &str) -> Result<maraton_model::ModelConfig, ModelError> {
    let dir = std::env::temp_dir().join(format!(
        "maraton-loopback-{}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    let models = dir.join("models.toml");
    let app = dir.join("maraton.toml");
    let base = std::fs::read_to_string(default_models_path()).unwrap();
    std::fs::write(
        &models,
        base.replace("http://127.0.0.1:8080/v1", base_url),
    )
    .unwrap();
    std::fs::write(
        &app,
        "[runtime]\nhost_control = \"disabled\"\nexternal_agents = \"disabled\"\n\n[model]\nconfig_path = \"config/models.toml\"\n",
    )
    .unwrap();
    load_model_config(Some(&models), Some(&app))
}

#[test]
fn loopback_ipv4_url_is_accepted() {
    let config = load_with_base_url("http://127.0.0.1:8080/v1").unwrap();
    assert_eq!(config.base_url, "http://127.0.0.1:8080/v1");
    assert!(!config.allow_fallback);
    assert!(!config.allow_cloud);
}

#[test]
fn loopback_localhost_url_is_accepted() {
    let config = load_with_base_url("http://localhost:8080/v1").unwrap();
    assert_eq!(config.base_url, "http://localhost:8080/v1");
}

#[test]
fn loopback_ipv6_url_is_accepted() {
    let config = load_with_base_url("http://[::1]:8080/v1").unwrap();
    assert_eq!(config.base_url, "http://[::1]:8080/v1");
}

#[test]
fn remote_hostname_is_rejected() {
    assert!(load_with_base_url("http://evil.example/v1").is_err());
}

#[test]
fn userinfo_localhost_bypass_is_rejected() {
    assert!(load_with_base_url("http://localhost:8080@evil.example/v1").is_err());
}

#[test]
fn dotted_loopback_lookalike_hostname_is_rejected() {
    assert!(load_with_base_url("http://127.0.0.1.evil.example:8080/v1").is_err());
}

#[test]
fn https_remote_url_is_rejected() {
    assert!(load_with_base_url("https://evil.example/v1").is_err());
}

#[test]
fn file_scheme_is_rejected() {
    assert!(load_with_base_url("file:///tmp/model").is_err());
}

#[test]
fn userinfo_on_loopback_hosts_is_rejected() {
    for url in [
        "http://user@127.0.0.1:8080/v1",
        "http://user:pass@localhost:8080/v1",
        "http://user@[::1]:8080/v1",
        "http://localhost:8080@127.0.0.1/v1",
    ] {
        assert!(
            load_with_base_url(url).is_err(),
            "userinfo URL kabul edilmemeli: {url}"
        );
    }
}

#[test]
fn invalid_or_unexpected_port_and_scheme_are_rejected() {
    for url in [
        "http://127.0.0.1/v1",
        "http://127.0.0.1:0/v1",
        "http://127.0.0.1:99999/v1",
        "https://127.0.0.1:8080/v1",
        "not-a-url",
        "://bad",
    ] {
        assert!(
            load_with_base_url(url).is_err(),
            "geçersiz URL kabul edilmemeli: {url}"
        );
    }
}
