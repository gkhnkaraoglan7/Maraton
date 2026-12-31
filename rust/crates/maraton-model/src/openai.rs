use crate::cancel::CancellationToken;
use crate::config::ModelConfig;
use crate::error::ModelError;
use crate::provider::{ModelProvider, ProviderStatus};
use crate::sse::{parse_chat_response, split_sse_events, StreamAssembler};
use crate::types::{ChatRequest, ChatResponse, StreamEvent, ToolChoice};
use async_trait::async_trait;
use futures_util::StreamExt;
use reqwest::{redirect::Policy, Client, StatusCode, Url};
use serde_json::{json, Value};
use std::time::Duration;

pub struct OpenAiCompatibleClient {
    config: ModelConfig,
    http: Client,
    chat_url: Url,
    health_url: Url,
    models_url: Url,
}

impl std::fmt::Debug for OpenAiCompatibleClient {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OpenAiCompatibleClient")
            .field("config", &self.config)
            .field("api_key", &"[redacted]")
            .finish()
    }
}

impl OpenAiCompatibleClient {
    pub fn new(config: ModelConfig) -> Result<Self, ModelError> {
        let base = Url::parse(&config.base_url)
            .map_err(|_| ModelError::InvalidResponse("geçersiz endpoint".into()))?;
        if base.scheme() != "http" && base.scheme() != "https" {
            return Err(ModelError::InvalidResponse("geçersiz endpoint".into()));
        }
        if !config.allow_cloud {
            require_loopback_url(&base)?;
        }
        if config.allow_fallback {
            return Err(ModelError::Invalid("fallback yasaktır".into()));
        }
        if !config.model.is_empty() && config.model != "Qwen3.5-9B" && config.provider_kind == "llama-cpp"
        {
            return Err(ModelError::Invalid(
                "tek ana model Qwen3.5-9B olmalıdır".into(),
            ));
        }
        let chat_url = join_under_base(&base, &config.chat_completions_path)?;
        let health_url = join_health(&base, &config.health_path)?;
        let models_url = join_under_base(&base, &config.models_path)?;
        let http = Client::builder()
            .connect_timeout(Duration::from_millis(config.connect_timeout_ms))
            .timeout(Duration::from_millis(config.request_timeout_ms))
            .redirect(Policy::none())
            .no_proxy()
            .build()
            .map_err(|err| ModelError::ModelUnavailable(redact_error(&err.to_string())))?;
        Ok(Self {
            config,
            http,
            chat_url,
            health_url,
            models_url,
        })
    }

    pub fn default_request(&self, messages: Vec<crate::types::ChatMessage>) -> ChatRequest {
        ChatRequest {
            messages,
            model: Some(self.config.model.clone()),
            tools: Vec::new(),
            tool_choice: Some(ToolChoice::Auto),
            temperature: Some(self.config.temperature),
            max_tokens: Some(self.config.max_tokens),
            timeout_ms: self.config.request_timeout_ms,
            stream: false,
        }
    }

    fn authorize(&self, builder: reqwest::RequestBuilder) -> reqwest::RequestBuilder {
        if let Some(key) = self.config.api_key() {
            builder.bearer_auth(key)
        } else {
            builder
        }
    }

    fn locked_model(&self, request: &ChatRequest) -> Result<String, ModelError> {
        if self.config.model.is_empty() {
            return Err(ModelError::ModelUnavailable("model adı yapılandırılmadı".into()));
        }
        if let Some(requested) = request.model.as_deref().filter(|value| !value.is_empty()) {
            if requested != self.config.model {
                return Err(ModelError::Invalid(
                    "istek modeli yapılandırılmış modelden farklı olamaz".into(),
                ));
            }
        }
        Ok(self.config.model.clone())
    }

    fn body(&self, request: &ChatRequest, stream: bool) -> Result<Value, ModelError> {
        let model = self.locked_model(request)?;
        let mut payload = json!({
            "model": model,
            "messages": request.messages,
            "temperature": request.temperature.unwrap_or(self.config.temperature),
            "max_tokens": request.max_tokens.unwrap_or(self.config.max_tokens),
            "stream": stream,
        });
        if self.config.tool_calling && !request.tools.is_empty() {
            payload["tools"] = Value::Array(request.tools.clone());
            payload["tool_choice"] = json!(request
                .tool_choice
                .clone()
                .unwrap_or(ToolChoice::Auto)
                .as_openai());
        }
        Ok(payload)
    }

    async fn send_with_retry(
        &self,
        request: &ChatRequest,
        cancellation: &CancellationToken,
        stream: bool,
    ) -> Result<reqwest::Response, ModelError> {
        let mut attempt = 0;
        loop {
            attempt += 1;
            if cancellation.is_cancelled() {
                return Err(ModelError::Cancelled);
            }
            let builder = self
                .authorize(self.http.post(self.chat_url.clone()))
                .timeout(self.request_timeout(request))
                .json(&self.body(request, stream)?);
            let result = tokio::select! {
                _ = cancellation.cancelled() => Err(ModelError::Cancelled),
                response = builder.send() => response.map_err(map_reqwest_error),
            };
            match result {
                Ok(response) => {
                    let status = response.status();
                    if status.is_success() {
                        return Ok(response);
                    }
                    let retryable = status == StatusCode::TOO_MANY_REQUESTS || status.is_server_error();
                    if retryable && attempt < self.config.max_attempts {
                        self.sleep_or_cancel(cancellation).await?;
                        continue;
                    }
                    return Err(ModelError::HttpError {
                        status: status.as_u16(),
                        message: status.canonical_reason().unwrap_or("http").into(),
                    });
                }
                Err(ModelError::Cancelled) => return Err(ModelError::Cancelled),
                Err(err) if retryable_transport(&err, self.config.retry_on_timeout) && attempt < self.config.max_attempts => {
                    self.sleep_or_cancel(cancellation).await?;
                }
                Err(err) => return Err(err),
            }
        }
    }

    async fn sleep_or_cancel(&self, cancellation: &CancellationToken) -> Result<(), ModelError> {
        tokio::select! {
            _ = cancellation.cancelled() => Err(ModelError::Cancelled),
            _ = tokio::time::sleep(Duration::from_millis(self.config.backoff_ms)) => Ok(()),
        }
    }

    fn request_timeout(&self, request: &ChatRequest) -> Duration {
        let millis = if request.timeout_ms == 0 {
            self.config.request_timeout_ms
        } else {
            request.timeout_ms
        };
        Duration::from_millis(millis)
    }
}

#[async_trait]
impl ModelProvider for OpenAiCompatibleClient {
    fn status(&self) -> ProviderStatus {
        ProviderStatus {
            kind: self.config.provider_kind.clone(),
            name: self.config.provider_name.clone(),
            base_url: self.config.base_url.clone(),
            model: self.config.model.clone(),
            streaming: self.config.streaming,
            tool_calling: self.config.tool_calling,
        }
    }

    async fn chat(
        &self,
        request: &ChatRequest,
        cancellation: &CancellationToken,
    ) -> Result<ChatResponse, ModelError> {
        let response = self.send_with_retry(request, cancellation, false).await?;
        let text = tokio::select! {
            _ = cancellation.cancelled() => return Err(ModelError::Cancelled),
            body = response.text() => body.map_err(map_reqwest_error)?,
        };
        let payload: Value = serde_json::from_str(&text)
            .map_err(|_| ModelError::InvalidJson("yanıt JSON değil".into()))?;
        parse_chat_response(&payload)
    }

    async fn chat_stream(
        &self,
        request: &ChatRequest,
        cancellation: &CancellationToken,
        on_event: &mut (dyn FnMut(StreamEvent) + Send),
    ) -> Result<ChatResponse, ModelError> {
        let response = self.send_with_retry(request, cancellation, true).await?;
        let mut stream = response.bytes_stream();
        let mut buffer = String::new();
        let mut assembler = StreamAssembler::new();
        loop {
            tokio::select! {
                _ = cancellation.cancelled() => {
                    on_event(StreamEvent::Error { message: "cancelled".into() });
                    return Err(ModelError::Cancelled);
                }
                chunk = stream.next() => {
                    match chunk {
                        None => break,
                        Some(Err(err)) => {
                            let mapped = map_reqwest_error(err);
                            on_event(StreamEvent::Error { message: mapped.to_string() });
                            return Err(ModelError::StreamInterrupted(mapped.to_string()));
                        }
                        Some(Ok(bytes)) => {
                            buffer.push_str(&String::from_utf8_lossy(&bytes));
                            for data in split_sse_events(&mut buffer) {
                                match assembler.push_data(&data, on_event) {
                                    Ok(true) => {
                                        let finished = assembler.finish();
                                        if finished.is_ok() {
                                            on_event(StreamEvent::Completed);
                                        }
                                        return finished;
                                    }
                                    Ok(false) => {}
                                    Err(err) => {
                                        on_event(StreamEvent::Error { message: err.to_string() });
                                        return Err(err);
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
        if !buffer.trim().is_empty() {
            return Err(ModelError::StreamInterrupted("akış tamamlanmadan kesildi".into()));
        }
        let finished = assembler.finish();
        if finished.is_ok() {
            on_event(StreamEvent::Completed);
        }
        finished
    }

    async fn health_check(&self, cancellation: &CancellationToken) -> Result<(), ModelError> {
        if cancellation.is_cancelled() {
            return Err(ModelError::Cancelled);
        }
        let builder = self
            .authorize(self.http.get(self.health_url.clone()))
            .timeout(Duration::from_millis(self.config.request_timeout_ms));
        let response = tokio::select! {
            _ = cancellation.cancelled() => return Err(ModelError::Cancelled),
            result = builder.send() => result.map_err(map_reqwest_error)?,
        };
        if response.status().is_success() {
            Ok(())
        } else {
            Err(ModelError::HttpError {
                status: response.status().as_u16(),
                message: "health check başarısız".into(),
            })
        }
    }

    async fn verify_ready(&self, cancellation: &CancellationToken) -> Result<(), ModelError> {
        self.health_check(cancellation).await?;
        let builder = self
            .authorize(self.http.get(self.models_url.clone()))
            .timeout(Duration::from_millis(self.config.request_timeout_ms));
        let response = tokio::select! {
            _ = cancellation.cancelled() => return Err(ModelError::Cancelled),
            result = builder.send() => result.map_err(map_reqwest_error)?,
        };
        if !response.status().is_success() {
            return Err(ModelError::ModelUnavailable(
                "model kimliği doğrulanamadı".into(),
            ));
        }
        let text = response
            .text()
            .await
            .map_err(map_reqwest_error)?;
        let payload: Value = serde_json::from_str(&text)
            .map_err(|_| ModelError::InvalidJson("models yanıtı JSON değil".into()))?;
        let ids = payload
            .get("data")
            .and_then(Value::as_array)
            .ok_or_else(|| ModelError::ModelUnavailable("model listesi yok".into()))?;
        let found = ids.iter().any(|item| {
            item.get("id")
                .and_then(Value::as_str)
                .is_some_and(|id| id == self.config.model)
        });
        if found {
            Ok(())
        } else {
            Err(ModelError::ModelUnavailable(format!(
                "çalışan model {} değil",
                self.config.model
            )))
        }
    }
}

fn join_under_base(base: &Url, path: &str) -> Result<Url, ModelError> {
    let trimmed = path.trim_start_matches('/');
    let mut base = base.clone();
    if !base.path().ends_with('/') {
        let mut owned = base.path().to_string();
        owned.push('/');
        base.set_path(&owned);
    }
    base.join(trimmed)
        .map_err(|_| ModelError::InvalidResponse("geçersiz endpoint".into()))
}

fn require_loopback_url(base: &Url) -> Result<(), ModelError> {
    match base.host_str() {
        Some("127.0.0.1" | "localhost" | "::1") => Ok(()),
        _ => Err(ModelError::Invalid(
            "model uç noktası yalnızca yerel loopback olabilir".into(),
        )),
    }
}

fn join_health(base: &Url, path: &str) -> Result<Url, ModelError> {
    if path.starts_with('/') {
        let mut origin = base.clone();
        origin.set_path(path);
        origin.set_query(None);
        Ok(origin)
    } else {
        join_under_base(base, path)
    }
}

fn map_reqwest_error(err: reqwest::Error) -> ModelError {
    if err.is_timeout() {
        if err.is_connect() {
            ModelError::ConnectionTimeout
        } else {
            ModelError::RequestTimeout
        }
    } else if err.is_connect() {
        ModelError::ConnectionRefused
    } else {
        ModelError::ModelUnavailable(redact_error(&err.to_string()))
    }
}

fn retryable_transport(err: &ModelError, retry_on_timeout: bool) -> bool {
    matches!(err, ModelError::ConnectionRefused | ModelError::ConnectionTimeout)
        || (retry_on_timeout && matches!(err, ModelError::RequestTimeout))
}

fn redact_error(message: &str) -> String {
    if let Ok(key) = std::env::var("MARATON_MODEL_API_KEY") {
        if !key.is_empty() && message.contains(&key) {
            return message.replace(&key, "[redacted]");
        }
    }
    message.to_string()
}
