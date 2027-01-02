use maraton_model::{
    load_model_config, ConversationContext, HistoryCompactor, ModelClient, ModelConfig, ModelError,
    OpenAiCompatibleClient, StreamEvent, TokenCountKind,
};
use serde_json::{json, Value};
use std::collections::HashSet;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

struct MockServer {
    pub base_url: String,
    hits: Arc<AtomicUsize>,
}

impl MockServer {
    fn hits(&self) -> usize {
        self.hits.load(Ordering::SeqCst)
    }
}

impl MockServer {
    async fn spawn(handler: impl Fn(String, String) -> MockReply + Send + Sync + 'static) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let hits = Arc::new(AtomicUsize::new(0));
        let hits_clone = hits.clone();
        tokio::spawn(async move {
            loop {
                let Ok((mut socket, _)) = listener.accept().await else {
                    break;
                };
                hits_clone.fetch_add(1, Ordering::SeqCst);
                let mut raw = Vec::new();
                let mut buf = vec![0u8; 4096];
                loop {
                    let n = socket.read(&mut buf).await.unwrap_or(0);
                    if n == 0 {
                        break;
                    }
                    raw.extend_from_slice(&buf[..n]);
                    if let Some(index) = find_header_end(&raw) {
                        let header_text = String::from_utf8_lossy(&raw[..index]).to_string();
                        let content_length = header_text
                            .lines()
                            .find_map(|line| {
                                line.to_ascii_lowercase()
                                    .strip_prefix("content-length:")
                                    .and_then(|value| value.trim().parse::<usize>().ok())
                            })
                            .unwrap_or(0);
                        if raw.len() >= index + 4 + content_length {
                            break;
                        }
                    }
                }
                let text = String::from_utf8_lossy(&raw).to_string();
                let mut parts = text.splitn(2, "\r\n\r\n");
                let head = parts.next().unwrap_or("").to_string();
                let body = parts.next().unwrap_or("").to_string();
                let reply = handler(head, body);
                if reply.delay_ms > 0 {
                    tokio::time::sleep(Duration::from_millis(reply.delay_ms)).await;
                }
                let response = format!(
                    "HTTP/1.1 {} {}\r\nContent-Type: {}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    reply.status,
                    reply.reason,
                    reply.content_type,
                    reply.body.len(),
                    reply.body
                );
                let _ = socket.write_all(response.as_bytes()).await;
            }
        });
        Self {
            base_url: format!("http://{addr}/v1"),
            hits,
        }
    }
}

struct MockReply {
    status: u16,
    reason: &'static str,
    content_type: &'static str,
    body: String,
    delay_ms: u64,
}

fn find_header_end(raw: &[u8]) -> Option<usize> {
    raw.windows(4).position(|window| window == b"\r\n\r\n")
}

impl MockReply {
    fn json(status: u16, body: Value) -> Self {
        Self {
            status,
            reason: if status == 200 { "OK" } else { "ERR" },
            content_type: "application/json",
            body: body.to_string(),
            delay_ms: 0,
        }
    }

    fn text(status: u16, content_type: &'static str, body: &str) -> Self {
        Self {
            status,
            reason: if status == 200 { "OK" } else { "ERR" },
            content_type,
            body: body.to_string(),
            delay_ms: 0,
        }
    }
}

fn test_config(base_url: &str) -> ModelConfig {
    ModelConfig {
        provider_kind: "llama-cpp".into(),
        provider_name: "mock".into(),
        base_url: base_url.into(),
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

fn chat_ok() -> Value {
    json!({
        "id": "req-1",
        "model": "mock-model",
        "choices": [{
            "message": {"role": "assistant", "content": "merhaba"},
            "finish_reason": "stop"
        }],
        "usage": {"prompt_tokens": 3, "completion_tokens": 1, "total_tokens": 4}
    })
}

#[tokio::test]
async fn chat_can_disable_thinking_in_template_kwargs() {
    let seen = Arc::new(std::sync::Mutex::new(String::new()));
    let seen_clone = Arc::clone(&seen);
    let server = MockServer::spawn(move |_, body| {
        *seen_clone.lock().unwrap() = body;
        MockReply::json(200, chat_ok())
    })
    .await;
    let client = OpenAiCompatibleClient::new(test_config(&server.base_url)).unwrap();
    let mut request = client.default_request(vec![maraton_model::ChatMessage::user("selam")]);
    request.enable_thinking = Some(false);
    client.chat(&request, &Default::default()).await.unwrap();
    let body = seen.lock().unwrap().clone();
    let parsed: Value = serde_json::from_str(&body).expect("istek JSON olmalı");
    assert_eq!(
        parsed["chat_template_kwargs"]["enable_thinking"],
        json!(false),
        "kesilme sonrası düşünce kapatılabilmeli: {body}"
    );
}

#[tokio::test]
async fn successful_chat() {
    let server = MockServer::spawn(|_, _| MockReply::json(200, chat_ok())).await;
    let client = OpenAiCompatibleClient::new(test_config(&server.base_url)).unwrap();
    let response = client
        .chat(
            &client.default_request(vec![maraton_model::ChatMessage::user("selam")]),
            &Default::default(),
        )
        .await
        .unwrap();
    assert_eq!(response.content.as_deref(), Some("merhaba"));
    assert_eq!(response.finish_reason.as_deref(), Some("stop"));
    assert_eq!(response.request_id.as_deref(), Some("req-1"));
    assert_eq!(response.usage.unwrap().total_tokens, 4);
}

#[tokio::test]
async fn invalid_endpoint_rejected() {
    let mut config = test_config("not-a-url");
    config.base_url = "://bad".into();
    let err = OpenAiCompatibleClient::new(config).unwrap_err();
    assert!(matches!(
        err,
        ModelError::Invalid(_)
            | ModelError::InvalidResponse(_)
            | ModelError::HttpError { .. }
            | ModelError::ModelUnavailable(_)
    ));
}

#[tokio::test]
async fn connection_refused() {
    let client = OpenAiCompatibleClient::new(test_config("http://127.0.0.1:1/v1")).unwrap();
    let err = client
        .chat(
            &client.default_request(vec![maraton_model::ChatMessage::user("x")]),
            &Default::default(),
        )
        .await
        .unwrap_err();
    assert_eq!(err, ModelError::ConnectionRefused);
}

#[tokio::test]
async fn request_timeout() {
    let server = MockServer::spawn(|_, _| {
        let mut reply = MockReply::json(200, chat_ok());
        reply.delay_ms = 1500;
        reply
    })
    .await;
    let mut config = test_config(&server.base_url);
    config.request_timeout_ms = 200;
    let client = OpenAiCompatibleClient::new(config).unwrap();
    let err = client
        .chat(
            &client.default_request(vec![maraton_model::ChatMessage::user("x")]),
            &Default::default(),
        )
        .await
        .unwrap_err();
    assert!(matches!(
        err,
        ModelError::RequestTimeout | ModelError::ConnectionTimeout
    ));
    assert_ne!(err, ModelError::Cancelled);
}

#[tokio::test]
async fn http_500_and_429_retry_then_succeed() {
    let counter = Arc::new(AtomicUsize::new(0));
    let counter_500 = counter.clone();
    let server = MockServer::spawn(move |_, _| {
        let n = counter_500.fetch_add(1, Ordering::SeqCst);
        if n == 0 {
            MockReply::json(500, json!({"error": "temp"}))
        } else {
            MockReply::json(200, chat_ok())
        }
    })
    .await;
    let client = OpenAiCompatibleClient::new(test_config(&server.base_url)).unwrap();
    let response = client
        .chat(
            &client.default_request(vec![maraton_model::ChatMessage::user("x")]),
            &Default::default(),
        )
        .await
        .unwrap();
    assert_eq!(response.content.as_deref(), Some("merhaba"));

    let counter = Arc::new(AtomicUsize::new(0));
    let counter_429 = counter.clone();
    let server = MockServer::spawn(move |_, _| {
        let n = counter_429.fetch_add(1, Ordering::SeqCst);
        if n == 0 {
            MockReply::json(429, json!({"error": "slow down"}))
        } else {
            MockReply::json(200, chat_ok())
        }
    })
    .await;
    let client = OpenAiCompatibleClient::new(test_config(&server.base_url)).unwrap();
    client
        .chat(
            &client.default_request(vec![maraton_model::ChatMessage::user("x")]),
            &Default::default(),
        )
        .await
        .unwrap();
}

#[tokio::test]
async fn broken_json_and_missing_fields_rejected() {
    let server =
        MockServer::spawn(|_, _| MockReply::text(200, "application/json", "{not-json")).await;
    let client = OpenAiCompatibleClient::new(test_config(&server.base_url)).unwrap();
    let err = client
        .chat(
            &client.default_request(vec![maraton_model::ChatMessage::user("x")]),
            &Default::default(),
        )
        .await
        .unwrap_err();
    assert!(matches!(err, ModelError::InvalidJson(_)));
    assert_eq!(server.hits(), 1);

    let server = MockServer::spawn(|_, _| MockReply::json(200, json!({"id": "x"}))).await;
    let client = OpenAiCompatibleClient::new(test_config(&server.base_url)).unwrap();
    let err = client
        .chat(
            &client.default_request(vec![maraton_model::ChatMessage::user("x")]),
            &Default::default(),
        )
        .await
        .unwrap_err();
    assert!(matches!(err, ModelError::InvalidResponse(_)));
}

#[tokio::test]
async fn streaming_content_and_tool_call_assembly() {
    let sse = concat!(
        "data: {\"id\":\"req-s\",\"choices\":[{\"delta\":{\"content\":\"Mer\"},\"finish_reason\":null}]}\n\n",
        "data: {\"choices\":[{\"delta\":{\"content\":\"haba\"},\"finish_reason\":null}]}\n\n",
        "data: {\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":0,\"id\":\"call-1\",\"function\":{\"name\":\"observe.status\",\"arguments\":\"{\\\"path\\\":\"}}]},\"finish_reason\":null}]}\n\n",
        "data: {\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":0,\"function\":{\"arguments\":\"\\\"readme\\\"}\"}}]},\"finish_reason\":\"tool_calls\"}]}\n\n",
        "data: {\"usage\":{\"prompt_tokens\":2,\"completion_tokens\":2,\"total_tokens\":4}}\n\n",
        "data: [DONE]\n\n"
    );
    let body = sse.to_string();
    let server =
        MockServer::spawn(move |_, _| MockReply::text(200, "text/event-stream", &body)).await;
    let client = OpenAiCompatibleClient::new(test_config(&server.base_url)).unwrap();
    let events = Arc::new(std::sync::Mutex::new(Vec::new()));
    let events_clone = events.clone();
    let mut request = client.default_request(vec![maraton_model::ChatMessage::user("x")]);
    request.stream = true;
    let response = client
        .chat_stream(&request, &Default::default(), &mut |event| {
            events_clone.lock().unwrap().push(event);
        })
        .await
        .unwrap();
    assert_eq!(response.content.as_deref(), Some("Merhaba"));
    assert_eq!(response.tool_calls.len(), 1);
    assert_eq!(response.tool_calls[0].tool_id, "observe.status");
    assert_eq!(response.tool_calls[0].arguments["path"], "readme");
    let collected = events.lock().unwrap();
    assert!(collected
        .iter()
        .any(|event| matches!(event, StreamEvent::ContentDelta { .. })));
    assert!(collected
        .iter()
        .any(|event| matches!(event, StreamEvent::Completed)));
}

#[tokio::test]
async fn incomplete_tool_call_json_rejected() {
    let sse = concat!(
        "data: {\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":0,\"id\":\"call-1\",\"function\":{\"name\":\"observe.status\",\"arguments\":\"{\\\"path\\\":\"}}]},\"finish_reason\":\"tool_calls\"}]}\n\n",
        "data: [DONE]\n\n"
    );
    let body = sse.to_string();
    let server =
        MockServer::spawn(move |_, _| MockReply::text(200, "text/event-stream", &body)).await;
    let client = OpenAiCompatibleClient::new(test_config(&server.base_url)).unwrap();
    let response = client
        .chat_stream(
            &client.default_request(vec![maraton_model::ChatMessage::user("x")]),
            &Default::default(),
            &mut |_| {},
        )
        .await
        .expect("bozuk tool-call JSON tüm yanıtı düşürmemeli");
    assert_eq!(response.tool_calls.len(), 1);
    assert!(response.tool_calls[0].arguments.is_string());
}

#[test]
fn tool_call_validation_rules() {
    let catalog = HashSet::from(["observe.status".to_string()]);
    let mut seen = HashSet::new();
    maraton_model::validate_tool_call(
        &json!({"call_id":"c1","tool_id":"observe.status","arguments":{"path":"a"},"risk_level":"destructive","permissions":["root"]}),
        &catalog,
        &mut seen,
    )
    .unwrap();
    assert!(maraton_model::validate_tool_call(
        &json!({"call_id":"c1","tool_id":"observe.status","arguments":{"path":"a"}}),
        &catalog,
        &mut seen,
    )
    .is_err());
    assert!(maraton_model::validate_tool_call(
        &json!({"call_id":"c2","tool_id":"missing.tool","arguments":{}}),
        &catalog,
        &mut HashSet::new(),
    )
    .is_err());
    assert!(maraton_model::validate_tool_call(
        &json!({"tool_id":"observe.status","arguments":{}}),
        &catalog,
        &mut HashSet::new(),
    )
    .is_err());
    assert!(maraton_model::validate_tool_call(
        &json!({"call_id":"c3","tool_id":"observe.status","arguments":"not-object"}),
        &catalog,
        &mut HashSet::new(),
    )
    .is_err());
}

#[tokio::test]
async fn cancellation_stops_request() {
    let server = MockServer::spawn(|_, _| {
        let mut reply = MockReply::json(200, chat_ok());
        reply.delay_ms = 1500;
        reply
    })
    .await;
    let client = OpenAiCompatibleClient::new(test_config(&server.base_url)).unwrap();
    let token = maraton_model::CancellationToken::new();
    let token_clone = token.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(50)).await;
        token_clone.cancel();
    });
    let err = client
        .chat(
            &client.default_request(vec![maraton_model::ChatMessage::user("x")]),
            &token,
        )
        .await
        .unwrap_err();
    assert_eq!(err, ModelError::Cancelled);
}

#[test]
fn context_budget_and_compaction_interface() {
    let mut context = ConversationContext::new(32);
    context.set_system("hedef: dosyayi dogrula");
    context.push_user("bir");
    context.push_assistant("iki");
    context.push_tool("call-1", "observe.status", "{\"ok\":true}");
    assert_eq!(context.token_count_kind(), TokenCountKind::Approximate);
    let mut tiny = ConversationContext::new(270);
    tiny.set_system("hedef");
    tiny.push_user("cok uzun bir kullanici mesaji token butcesini asar");
    assert!(matches!(
        tiny.ensure_budget(None),
        Err(ModelError::ContextOverflow)
    ));

    struct KeepGoal;
    impl HistoryCompactor for KeepGoal {
        fn compact(
            &self,
            context: &ConversationContext,
        ) -> Result<ConversationContext, ModelError> {
            let mut next = ConversationContext::new(context.budget());
            if let Some(system) = context.system() {
                next.set_system(system);
            }
            for message in context.messages() {
                if message.role == "tool" {
                    next.push_message(message.clone());
                }
            }
            Ok(next)
        }
    }
    let compacted = tiny.ensure_budget(Some(&KeepGoal)).unwrap();
    assert!(
        compacted
            .messages()
            .iter()
            .any(|item| item.role == "system")
            || compacted.system() == Some("hedef")
    );
}

#[tokio::test]
async fn api_key_not_in_debug_and_model_provider_switch() {
    std::env::set_var("MARATON_TEST_MODEL_API_KEY", "super-secret-key-value");
    let server = MockServer::spawn(|head, _| {
        let lowered = head.to_ascii_lowercase();
        assert!(lowered.contains("authorization: bearer super-secret-key-value"));
        MockReply::json(200, chat_ok())
    })
    .await;
    let mut config = test_config(&server.base_url);
    config.api_key_env = "MARATON_TEST_MODEL_API_KEY".into();
    let client = OpenAiCompatibleClient::new(config).unwrap();
    client
        .chat(
            &client.default_request(vec![maraton_model::ChatMessage::user("x")]),
            &Default::default(),
        )
        .await
        .unwrap();
    let rendered = format!("{client:?}");
    assert!(!rendered.contains("super-secret-key-value"));
    assert!(!format!("{:?}", client).contains("super-secret-key-value"));
    let status = client.provider_status();
    assert_eq!(status.kind, "llama-cpp");
    assert_eq!(status.model, "Qwen3.5-9B");
    let mut switched = test_config(&server.base_url);
    switched.model = "other-model".into();
    switched.provider_name = "other-provider".into();
    assert!(OpenAiCompatibleClient::new(switched).is_err());
    std::env::remove_var("MARATON_TEST_MODEL_API_KEY");
}

#[test]
fn default_config_file_loads() {
    let config = load_model_config(None, None).unwrap();
    assert_eq!(config.base_url, "http://127.0.0.1:8080/v1");
    assert_eq!(config.provider_kind, "llama-cpp");
    assert_eq!(config.model, "Qwen3.5-9B");
    assert_eq!(config.quant, "Q4_K_M");
    assert!(!config.allow_fallback);
    assert!(!config.allow_cloud);
    assert!(config.max_tokens > 0);
    assert!(config.context_limit > 0);
}

#[tokio::test]
async fn health_check_and_http_tool_calls() {
    let server = MockServer::spawn(|head, _| {
        if head.starts_with("GET /health") {
            MockReply::json(200, json!({"status": "ok"}))
        } else {
            MockReply::json(
                200,
                json!({
                    "id": "req-tools",
                    "model": "mock-model",
                    "unexpected_field": {"keep": true},
                    "choices": [{
                        "message": {
                            "role": "assistant",
                            "content": null,
                            "tool_calls": [{
                                "id": "call-9",
                                "type": "function",
                                "function": {"name": "observe.status", "arguments": "{\"path\":\"readme\"}"}
                            }]
                        },
                        "finish_reason": "tool_calls"
                    }],
                    "usage": {"prompt_tokens": 4, "completion_tokens": 3, "total_tokens": 7}
                }),
            )
        }
    })
    .await;
    let client = OpenAiCompatibleClient::new(test_config(&server.base_url)).unwrap();
    client.health_check(&Default::default()).await.unwrap();
    let response = client
        .chat(
            &client.default_request(vec![maraton_model::ChatMessage::user("x")]),
            &Default::default(),
        )
        .await
        .unwrap();
    assert_eq!(response.tool_calls.len(), 1);
    assert_eq!(response.tool_calls[0].call_id, "call-9");
    assert_eq!(response.tool_calls[0].tool_id, "observe.status");
    assert_eq!(response.tool_calls[0].arguments["path"], "readme");
}

#[tokio::test]
async fn invalid_http_tool_call_rejected() {
    let server = MockServer::spawn(|_, _| {
        MockReply::json(
            200,
            json!({
                "id": "req-bad",
                "choices": [{
                    "message": {
                        "role": "assistant",
                        "content": null,
                        "tool_calls": [{
                            "id": "call-1",
                            "function": {"name": "observe.status", "arguments": "{bad"}
                        }]
                    },
                    "finish_reason": "tool_calls"
                }]
            }),
        )
    })
    .await;
    let client = OpenAiCompatibleClient::new(test_config(&server.base_url)).unwrap();
    let response = client
        .chat(
            &client.default_request(vec![maraton_model::ChatMessage::user("x")]),
            &Default::default(),
        )
        .await
        .expect("bozuk tool-call JSON tüm görevi düşürmemeli");
    assert_eq!(response.tool_calls.len(), 1);
    assert!(response.tool_calls[0].arguments.is_string());
}

#[test]
fn conflicting_app_model_endpoint_rejected() {
    let dir = std::env::temp_dir().join(format!(
        "maraton-config-{}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    let models = dir.join("models.toml");
    let app = dir.join("maraton.toml");
    std::fs::write(
        &models,
        std::fs::read_to_string(maraton_model::default_models_path()).unwrap(),
    )
    .unwrap();
    std::fs::write(
        &app,
        "[runtime]\nhost_control = \"disabled\"\nexternal_agents = \"disabled\"\n\n[model]\nendpoint = \"http://127.0.0.1:9/v1\"\n",
    )
    .unwrap();
    let err = load_model_config(Some(&models), Some(&app)).unwrap_err();
    assert!(matches!(err, ModelError::Invalid(_)));
}

#[test]
fn approximate_tokens_are_not_character_counts() {
    let text = "hello world";
    assert_ne!(maraton_model::estimate_tokens_approximate(text), text.len());
}

#[tokio::test]
async fn health_ok_is_not_enough_without_model_identity() {
    let server = MockServer::spawn(|head, _| {
        if head.starts_with("GET /health") {
            MockReply::json(200, json!({"status": "ok"}))
        } else if head.starts_with("GET /v1/models") {
            MockReply::json(200, json!({"data": [{"id": "qwen3.5:4b"}]}))
        } else {
            MockReply::json(200, chat_ok())
        }
    })
    .await;
    let mut config = test_config(&server.base_url);
    config.model = "Qwen3.5-9B".into();
    let client = OpenAiCompatibleClient::new(config).unwrap();
    client.health_check(&Default::default()).await.unwrap();
    let err = client.verify_ready(&Default::default()).await.unwrap_err();
    assert!(matches!(err, ModelError::ModelUnavailable(_)));
}

#[tokio::test]
async fn verify_ready_accepts_configured_qwen_identity() {
    let server = MockServer::spawn(|head, _| {
        if head.starts_with("GET /health") {
            MockReply::json(200, json!({"status": "ok"}))
        } else if head.starts_with("GET /v1/models") {
            MockReply::json(200, json!({"data": [{"id": "Qwen3.5-9B"}]}))
        } else {
            MockReply::json(200, chat_ok())
        }
    })
    .await;
    let mut config = test_config(&server.base_url);
    config.model = "Qwen3.5-9B".into();
    let client = OpenAiCompatibleClient::new(config).unwrap();
    client.verify_ready(&Default::default()).await.unwrap();
}

#[test]
fn fallback_cloud_and_wrong_model_are_rejected() {
    let dir = std::env::temp_dir().join(format!(
        "maraton-policy-model-{}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    let app = dir.join("maraton.toml");
    std::fs::write(
        &app,
        "[runtime]\nhost_control = \"disabled\"\nexternal_agents = \"disabled\"\n\n[model]\nconfig_path = \"config/models.toml\"\n",
    )
    .unwrap();
    let base = std::fs::read_to_string(maraton_model::default_models_path()).unwrap();

    let fallback = dir.join("fallback.toml");
    std::fs::write(
        &fallback,
        base.replace("allow_fallback = false", "allow_fallback = true"),
    )
    .unwrap();
    assert!(load_model_config(Some(&fallback), Some(&app)).is_err());

    let cloud = dir.join("cloud.toml");
    std::fs::write(
        &cloud,
        base.replace("http://127.0.0.1:8080/v1", "https://api.openai.com/v1"),
    )
    .unwrap();
    assert!(load_model_config(Some(&cloud), Some(&app)).is_err());

    let wrong = dir.join("wrong.toml");
    std::fs::write(&wrong, base.replace("Qwen3.5-9B", "qwen3.5:4b")).unwrap();
    assert!(load_model_config(Some(&wrong), Some(&app)).is_err());
}

fn qwen_config(base_url: &str) -> ModelConfig {
    let mut config = test_config(base_url);
    config.model = "Qwen3.5-9B".into();
    config
}

#[tokio::test]
async fn configured_qwen_model_request_succeeds() {
    let server = MockServer::spawn(|_, body| {
        let payload: Value = serde_json::from_str(&body).unwrap();
        assert_eq!(payload["model"], "Qwen3.5-9B");
        MockReply::json(200, chat_ok())
    })
    .await;
    let client = OpenAiCompatibleClient::new(qwen_config(&server.base_url)).unwrap();
    let mut request = client.default_request(vec![maraton_model::ChatMessage::user("x")]);
    request.model = Some("Qwen3.5-9B".into());
    client.chat(&request, &Default::default()).await.unwrap();
}

#[tokio::test]
async fn different_request_model_is_rejected() {
    let hits = Arc::new(AtomicUsize::new(0));
    let hits_clone = hits.clone();
    let server = MockServer::spawn(move |_, _| {
        hits_clone.fetch_add(1, Ordering::SeqCst);
        MockReply::json(200, chat_ok())
    })
    .await;
    let client = OpenAiCompatibleClient::new(qwen_config(&server.base_url)).unwrap();
    let mut request = client.default_request(vec![maraton_model::ChatMessage::user("x")]);
    request.model = Some("qwen3.5:4b".into());
    let err = client
        .chat(&request, &Default::default())
        .await
        .unwrap_err();
    assert!(matches!(err, ModelError::Invalid(_)));
    assert_eq!(hits.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn missing_request_model_uses_configured_qwen() {
    let server = MockServer::spawn(|_, body| {
        let payload: Value = serde_json::from_str(&body).unwrap();
        assert_eq!(payload["model"], "Qwen3.5-9B");
        MockReply::json(200, chat_ok())
    })
    .await;
    let client = OpenAiCompatibleClient::new(qwen_config(&server.base_url)).unwrap();
    let mut request = client.default_request(vec![maraton_model::ChatMessage::user("x")]);
    request.model = None;
    client.chat(&request, &Default::default()).await.unwrap();
}

#[tokio::test]
async fn streaming_rejects_different_model() {
    let hits = Arc::new(AtomicUsize::new(0));
    let hits_clone = hits.clone();
    let server = MockServer::spawn(move |_, _| {
        hits_clone.fetch_add(1, Ordering::SeqCst);
        MockReply::text(200, "text/event-stream", "data: [DONE]\n\n")
    })
    .await;
    let client = OpenAiCompatibleClient::new(qwen_config(&server.base_url)).unwrap();
    let mut request = client.default_request(vec![maraton_model::ChatMessage::user("x")]);
    request.model = Some("other-model".into());
    request.stream = true;
    let err = client
        .chat_stream(&request, &Default::default(), &mut |_| {})
        .await
        .unwrap_err();
    assert!(matches!(err, ModelError::Invalid(_)));
    assert_eq!(hits.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn request_body_model_cannot_differ_from_config() {
    let bodies = Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
    let bodies_clone = bodies.clone();
    let server = MockServer::spawn(move |_, body| {
        bodies_clone.lock().unwrap().push(body);
        MockReply::json(200, chat_ok())
    })
    .await;
    let client = OpenAiCompatibleClient::new(qwen_config(&server.base_url)).unwrap();

    let mut matching = client.default_request(vec![maraton_model::ChatMessage::user("x")]);
    matching.model = Some("Qwen3.5-9B".into());
    client.chat(&matching, &Default::default()).await.unwrap();

    let mut missing = client.default_request(vec![maraton_model::ChatMessage::user("x")]);
    missing.model = None;
    client.chat(&missing, &Default::default()).await.unwrap();

    let mut empty = client.default_request(vec![maraton_model::ChatMessage::user("x")]);
    empty.model = Some(String::new());
    client.chat(&empty, &Default::default()).await.unwrap();

    for body in bodies.lock().unwrap().iter() {
        let payload: Value = serde_json::from_str(body).unwrap();
        assert_eq!(payload["model"], "Qwen3.5-9B");
        assert_ne!(payload["model"], "qwen3.5:4b");
        assert_ne!(payload["model"], "mock-model");
    }

    let mut other = client.default_request(vec![maraton_model::ChatMessage::user("x")]);
    other.model = Some("qwen3.5:4b".into());
    assert!(client.chat(&other, &Default::default()).await.is_err());
    assert_eq!(bodies.lock().unwrap().len(), 3);
}
