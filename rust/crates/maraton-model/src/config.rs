use crate::error::ModelError;
use reqwest::Url;
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Clone)]
pub struct ModelConfig {
    pub provider_kind: String,
    pub provider_name: String,
    pub base_url: String,
    pub health_path: String,
    pub models_path: String,
    pub chat_completions_path: String,
    pub model: String,
    pub quant: String,
    pub allow_fallback: bool,
    pub allow_cloud: bool,
    pub api_key_env: String,
    pub connect_timeout_ms: u64,
    pub request_timeout_ms: u64,
    pub max_tokens: u32,
    pub temperature: f64,
    pub context_limit: u32,
    pub streaming: bool,
    pub tool_calling: bool,
    pub max_attempts: u32,
    pub backoff_ms: u64,
    pub retry_on_timeout: bool,
}

impl std::fmt::Debug for ModelConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ModelConfig")
            .field("provider_kind", &self.provider_kind)
            .field("provider_name", &self.provider_name)
            .field("base_url", &self.base_url)
            .field("model", &self.model)
            .field("api_key_env", &self.api_key_env)
            .field("api_key", &"[redacted]")
            .finish()
    }
}

impl ModelConfig {
    pub fn api_key(&self) -> Option<String> {
        std::env::var(&self.api_key_env)
            .ok()
            .filter(|value| !value.is_empty())
    }
}

pub fn default_models_path() -> PathBuf {
    project_root().join("config").join("models.toml")
}

fn default_app_path() -> PathBuf {
    project_root().join("config").join("maraton.toml")
}

fn project_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../..")
        .canonicalize()
        .unwrap_or_else(|_| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../.."))
}

pub fn load_model_config(
    models_path: Option<&Path>,
    app_path: Option<&Path>,
) -> Result<ModelConfig, ModelError> {
    let models_file = models_path
        .map(Path::to_path_buf)
        .unwrap_or_else(default_models_path);
    let app_file = app_path
        .map(Path::to_path_buf)
        .unwrap_or_else(default_app_path);
    let models_text = fs::read_to_string(&models_file)
        .map_err(|_| ModelError::Invalid("model yapılandırması okunamadı".into()))?;
    let app_text = fs::read_to_string(&app_file)
        .map_err(|_| ModelError::Invalid("uygulama yapılandırması okunamadı".into()))?;
    let models: toml::Value = toml::from_str(&models_text)
        .map_err(|_| ModelError::Invalid("model yapılandırması okunamadı".into()))?;
    let app: toml::Value = toml::from_str(&app_text)
        .map_err(|_| ModelError::Invalid("uygulama yapılandırması okunamadı".into()))?;

    if let Some(model_table) = app.get("model") {
        if model_table.get("endpoint").is_some() || model_table.get("context_length").is_some() {
            return Err(ModelError::Invalid(
                "model ayarları yalnızca config/models.toml içinde tutulmalıdır".into(),
            ));
        }
        if let Some(path) = model_table.get("config_path").and_then(|v| v.as_str()) {
            if path != "config/models.toml" {
                return Err(ModelError::Invalid(
                    "maraton.toml model.config_path config/models.toml olmalıdır".into(),
                ));
            }
        }
    }

    let provider = table(&models, "provider")?;
    let endpoint = table(&models, "endpoint")?;
    let model = table(&models, "model")?;
    let timeouts = table(&models, "timeouts")?;
    let retry = table(&models, "retry")?;
    let auth = models.get("auth");

    let kind = string(provider, "kind")?;
    if kind != "llama-cpp" {
        return Err(ModelError::Invalid(
            "bu fazda yalnızca yerel llama-cpp sağlayıcısı vardır".into(),
        ));
    }
    let model_name = string(model, "name")?;
    if model_name != "Qwen3.5-9B" {
        return Err(ModelError::Invalid(
            "tek ana model Qwen3.5-9B olmalıdır".into(),
        ));
    }
    let quant = string(model, "quant")?;
    if quant != "Q4_K_M" {
        return Err(ModelError::Invalid(
            "Qwen3.5-9B için yalnızca Q4_K_M kullanılabilir".into(),
        ));
    }
    let guard = models.get("guard");
    let allow_fallback = guard
        .and_then(|v| v.get("allow_fallback"))
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    let allow_cloud = guard
        .and_then(|v| v.get("allow_cloud"))
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    if allow_fallback {
        return Err(ModelError::Invalid("fallback yasaktır".into()));
    }
    if allow_cloud {
        return Err(ModelError::Invalid("bulut bağlantısı yasaktır".into()));
    }
    let base_url = string(endpoint, "base_url")?;
    require_loopback_endpoint(&base_url)?;

    Ok(ModelConfig {
        provider_kind: kind,
        provider_name: string(provider, "name")?,
        base_url,
        health_path: string(endpoint, "health_path")?,
        models_path: endpoint
            .get("models_path")
            .and_then(|v| v.as_str())
            .unwrap_or("/models")
            .to_string(),
        chat_completions_path: string(endpoint, "chat_completions_path")?,
        model: model_name,
        quant,
        allow_fallback,
        allow_cloud,
        api_key_env: auth
            .and_then(|v| v.get("api_key_env"))
            .and_then(|v| v.as_str())
            .unwrap_or("MARATON_MODEL_API_KEY")
            .to_string(),
        connect_timeout_ms: (integer(timeouts, "connect_seconds")? as u64) * 1000,
        request_timeout_ms: (timeouts
            .get("request_seconds")
            .and_then(|v| v.as_integer())
            .or_else(|| {
                timeouts
                    .get("generate_seconds")
                    .and_then(|v| v.as_integer())
            })
            .ok_or_else(|| ModelError::Invalid("timeout eksik".into()))?
            as u64)
            * 1000,
        max_tokens: model
            .get("max_tokens")
            .and_then(|v| v.as_integer())
            .unwrap_or(512) as u32,
        temperature: model
            .get("temperature")
            .and_then(|v| v.as_float())
            .or_else(|| {
                model
                    .get("temperature")
                    .and_then(|v| v.as_integer())
                    .map(|n| n as f64)
            })
            .unwrap_or(0.2),
        context_limit: integer(model, "context_limit")? as u32,
        streaming: model
            .get("streaming")
            .and_then(|v| v.as_bool())
            .unwrap_or(true),
        tool_calling: model
            .get("tool_calling")
            .and_then(|v| v.as_bool())
            .unwrap_or(true),
        max_attempts: integer(retry, "max_attempts")? as u32,
        backoff_ms: (integer(retry, "backoff_seconds")? as u64) * 1000,
        retry_on_timeout: retry
            .get("retry_on_timeout")
            .and_then(|v| v.as_bool())
            .unwrap_or(false),
    })
}

pub(crate) fn parse_loopback_base_url(base_url: &str) -> Result<Url, ModelError> {
    let parsed = Url::parse(base_url)
        .map_err(|_| ModelError::Invalid("model uç noktası ayrıştırılamadı".into()))?;
    if parsed.scheme() != "http" {
        return Err(ModelError::Invalid(
            "model uç noktası yalnızca http olabilir".into(),
        ));
    }
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return Err(ModelError::Invalid(
            "model uç noktası kullanıcı bilgisi içeremez".into(),
        ));
    }
    match parsed.host_str() {
        // url crate IPv6 host_str değerini köşeli parantezle döndürebilir.
        Some("127.0.0.1" | "localhost" | "::1" | "[::1]") => {}
        _ => {
            return Err(ModelError::Invalid(
                "model uç noktası yalnızca yerel loopback olabilir".into(),
            ));
        }
    }
    match parsed.port() {
        Some(port) if (1..=65535).contains(&port) => {}
        _ => {
            return Err(ModelError::Invalid(
                "model uç noktası geçerli bir porta sahip olmalıdır".into(),
            ));
        }
    }
    if parsed.query().is_some() || parsed.fragment().is_some() {
        return Err(ModelError::Invalid(
            "model uç noktası beklenen yapıda olmalıdır".into(),
        ));
    }
    let path = parsed.path();
    if path != "/v1" && path != "/v1/" {
        return Err(ModelError::Invalid(
            "model uç noktası /v1 yolunu kullanmalıdır".into(),
        ));
    }
    Ok(parsed)
}

fn require_loopback_endpoint(base_url: &str) -> Result<(), ModelError> {
    parse_loopback_base_url(base_url).map(|_| ())
}

fn table<'a>(
    root: &'a toml::Value,
    name: &str,
) -> Result<&'a toml::map::Map<String, toml::Value>, ModelError> {
    root.get(name)
        .and_then(|v| v.as_table())
        .ok_or_else(|| ModelError::Invalid(format!("{name} tablosu eksik")))
}

fn string(table: &toml::map::Map<String, toml::Value>, key: &str) -> Result<String, ModelError> {
    table
        .get(key)
        .and_then(|v| v.as_str())
        .map(ToString::to_string)
        .ok_or_else(|| ModelError::Invalid(format!("{key} eksik")))
}

fn integer(table: &toml::map::Map<String, toml::Value>, key: &str) -> Result<i64, ModelError> {
    table
        .get(key)
        .and_then(|v| v.as_integer())
        .ok_or_else(|| ModelError::Invalid(format!("{key} eksik")))
}
