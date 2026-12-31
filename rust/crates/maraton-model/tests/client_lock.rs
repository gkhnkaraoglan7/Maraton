use maraton_model::{ModelClient, ModelConfig, OpenAiCompatibleClient};

fn valid_qwen_config() -> ModelConfig {
    ModelConfig {
        provider_kind: "llama-cpp".into(),
        provider_name: "local-llama-cpp".into(),
        base_url: "http://127.0.0.1:8080/v1".into(),
        health_path: "/health".into(),
        models_path: "/models".into(),
        chat_completions_path: "/chat/completions".into(),
        model: "Qwen3.5-9B".into(),
        quant: "Q4_K_M".into(),
        allow_fallback: false,
        allow_cloud: false,
        api_key_env: "MARATON_MODEL_API_KEY".into(),
        connect_timeout_ms: 500,
        request_timeout_ms: 800,
        max_tokens: 64,
        temperature: 0.1,
        context_limit: 128,
        streaming: true,
        tool_calling: true,
        max_attempts: 2,
        backoff_ms: 10,
        retry_on_timeout: false,
    }
}

#[test]
fn constructor_rejects_allow_cloud() {
    let mut config = valid_qwen_config();
    config.allow_cloud = true;
    assert!(OpenAiCompatibleClient::new(config).is_err());
}

#[test]
fn constructor_rejects_allow_fallback() {
    let mut config = valid_qwen_config();
    config.allow_fallback = true;
    assert!(OpenAiCompatibleClient::new(config).is_err());
}

#[test]
fn constructor_rejects_remote_provider_kind() {
    let mut config = valid_qwen_config();
    config.provider_kind = "remote".into();
    assert!(OpenAiCompatibleClient::new(config).is_err());
}

#[test]
fn constructor_rejects_different_model() {
    let mut config = valid_qwen_config();
    config.model = "qwen3.5:4b".into();
    assert!(OpenAiCompatibleClient::new(config).is_err());
}

#[test]
fn constructor_rejects_different_quant() {
    let mut config = valid_qwen_config();
    config.quant = "Q8_0".into();
    assert!(OpenAiCompatibleClient::new(config).is_err());
}

#[test]
fn constructor_rejects_remote_hostname() {
    let mut config = valid_qwen_config();
    config.base_url = "http://evil.example:8080/v1".into();
    assert!(OpenAiCompatibleClient::new(config).is_err());
}

#[test]
fn constructor_accepts_qwen_q4_loopback() {
    let client = OpenAiCompatibleClient::new(valid_qwen_config()).unwrap();
    let status = client.provider_status();
    assert_eq!(status.kind, "llama-cpp");
    assert_eq!(status.model, "Qwen3.5-9B");
}

#[test]
fn constructor_rejects_remote_hostname_even_if_allow_cloud() {
    let mut config = valid_qwen_config();
    config.allow_cloud = true;
    config.base_url = "https://api.openai.com/v1".into();
    assert!(OpenAiCompatibleClient::new(config).is_err());
}
