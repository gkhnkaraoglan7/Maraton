use serde_json::Value;
use std::collections::HashSet;
use std::fs;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Barrier, Mutex};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

struct MockModel {
    chat_hits: Arc<AtomicUsize>,
    chat_started: Arc<AtomicBool>,
    stop: Arc<AtomicBool>,
    port: u16,
    models_config: PathBuf,
}

impl MockModel {
    fn spawn(chat_delay_ms: u64, first_chat: Value, later_chat: Value) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").expect("geçici loopback portu bağlanmalı");
        listener
            .set_nonblocking(true)
            .expect("mock listener nonblocking");
        let port = listener.local_addr().unwrap().port();
        let models_config = write_test_models_config(port);
        let chat_hits = Arc::new(AtomicUsize::new(0));
        let chat_started = Arc::new(AtomicBool::new(false));
        let stop = Arc::new(AtomicBool::new(false));
        let hits = Arc::clone(&chat_hits);
        let started = Arc::clone(&chat_started);
        let stop_flag = Arc::clone(&stop);
        thread::spawn(move || {
            while !stop_flag.load(Ordering::SeqCst) {
                match listener.accept() {
                    Ok((stream, _)) => {
                        let hits = Arc::clone(&hits);
                        let started = Arc::clone(&started);
                        let first = first_chat.clone();
                        let later = later_chat.clone();
                        thread::spawn(move || {
                            handle_client(stream, chat_delay_ms, first, later, hits, started);
                        });
                    }
                    Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => {
                        thread::sleep(Duration::from_millis(10));
                    }
                    Err(_) => break,
                }
            }
        });
        thread::sleep(Duration::from_millis(30));
        Self {
            chat_hits,
            chat_started,
            stop,
            port,
            models_config,
        }
    }

    fn chat_hits(&self) -> usize {
        self.chat_hits.load(Ordering::SeqCst)
    }

    fn wait_for_chat(&self, timeout: Duration) {
        let started = Instant::now();
        while started.elapsed() < timeout {
            if self.chat_started.load(Ordering::SeqCst) {
                return;
            }
            thread::sleep(Duration::from_millis(20));
        }
        panic!("model sohbet isteği başlamadı");
    }
}

impl Drop for MockModel {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        let _ = TcpStream::connect(("127.0.0.1", self.port));
        thread::sleep(Duration::from_millis(40));
    }
}

fn handle_client(
    mut stream: TcpStream,
    chat_delay_ms: u64,
    first_chat: Value,
    later_chat: Value,
    chat_hits: Arc<AtomicUsize>,
    chat_started: Arc<AtomicBool>,
) {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
    let mut raw = Vec::new();
    let mut buf = [0u8; 4096];
    loop {
        match stream.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => {
                raw.extend_from_slice(&buf[..n]);
                if let Some(index) = find_header_end(&raw) {
                    let header = String::from_utf8_lossy(&raw[..index]);
                    let content_length = header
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
            Err(_) => break,
        }
    }
    let text = String::from_utf8_lossy(&raw);
    let request_line = text.lines().next().unwrap_or("");
    let (status, body) = if request_line.starts_with("GET /health") {
        (200, r#"{"status":"ok"}"#.to_string())
    } else if request_line.starts_with("GET /v1/models") || request_line.starts_with("GET /models")
    {
        (
            200,
            r#"{"data":[{"id":"Qwen3.5-9B","object":"model"}]}"#.to_string(),
        )
    } else if request_line.starts_with("GET /props") {
        (200, r#"{"n_ctx":10240}"#.to_string())
    } else if request_line.starts_with("POST /apply-template") {
        (200, r#"{"prompt":"cli-cancel"}"#.to_string())
    } else if request_line.starts_with("POST /tokenize") {
        (200, r#"{"tokens":[1,2,3,4]}"#.to_string())
    } else if request_line.contains("/chat/completions") {
        let hit = chat_hits.fetch_add(1, Ordering::SeqCst) + 1;
        chat_started.store(true, Ordering::SeqCst);
        if chat_delay_ms > 0 {
            thread::sleep(Duration::from_millis(chat_delay_ms));
        }
        let payload = if hit == 1 { first_chat } else { later_chat };
        (200, payload.to_string())
    } else {
        (404, r#"{"error":"not found"}"#.to_string())
    };
    let response = format!(
        "HTTP/1.1 {status} OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    let _ = stream.write_all(response.as_bytes());
}

fn find_header_end(raw: &[u8]) -> Option<usize> {
    raw.windows(4).position(|window| window == b"\r\n\r\n")
}

fn text_chat(content: &str) -> Value {
    serde_json::json!({
        "id": "req-cli",
        "model": "Qwen3.5-9B",
        "choices": [{
            "message": {"role": "assistant", "content": content},
            "finish_reason": "stop"
        }],
        "usage": {"prompt_tokens": 8, "completion_tokens": 4, "total_tokens": 12}
    })
}

fn tool_chat() -> Value {
    serde_json::json!({
        "id": "req-cli-tool",
        "model": "Qwen3.5-9B",
        "choices": [{
            "message": {
                "role": "assistant",
                "content": null,
                "tool_calls": [{
                    "id": "call-hold",
                    "type": "function",
                    "function": {
                        "name": "terminal.run",
                        "arguments": "{\"executable\":\"cat\",\"argv\":[\"hold.fifo\"],\"timeout_ms\":7000}"
                    }
                }]
            },
            "finish_reason": "tool_calls"
        }],
        "usage": {"prompt_tokens": 8, "completion_tokens": 4, "total_tokens": 12}
    })
}

fn temp_root(name: &str) -> PathBuf {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    loop {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let seq = NEXT.fetch_add(1, Ordering::Relaxed);
        let root = std::env::temp_dir().join(format!(
            "maraton-cli-cancel-{name}-{}-{nanos}-{seq}",
            std::process::id()
        ));
        match fs::create_dir(&root) {
            Ok(()) => return root,
            Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(err) => panic!("geçici dizin oluşturulamadı {}: {err}", root.display()),
        }
    }
}

fn production_models_toml() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../config/models.toml")
}

fn write_test_models_config(port: u16) -> PathBuf {
    let text = fs::read_to_string(production_models_toml()).expect("üretim models.toml okunmalı");
    let rewritten = text.replace(
        "base_url = \"http://127.0.0.1:8080/v1\"",
        &format!("base_url = \"http://127.0.0.1:{port}/v1\""),
    );
    assert_ne!(
        rewritten, text,
        "test models.toml üretim 8080 uç noktasını değiştirmeli"
    );
    let path = temp_root("models").join("models.toml");
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(&path, rewritten).unwrap();
    path
}

fn spawn_cli(
    project: &Path,
    memory: &Path,
    models_config: &Path,
    extra_env: &[(&str, &str)],
) -> Child {
    let mut command = Command::new(env!("CARGO_BIN_EXE_maraton"));
    command
        .args([
            "--goal",
            "iptal ve zaman aşımı yaşam döngüsünü dene",
            "--project",
            project.to_str().unwrap(),
            "--memory",
            memory.to_str().unwrap(),
            "--permission",
            "observe",
        ])
        .env("MARATON_MODELS_CONFIG", models_config)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    for (key, value) in extra_env {
        command.env(key, value);
    }
    command.spawn().expect("maraton CLI başlamalı")
}

fn send_signal(child: &Child, signal: &str) {
    let status = Command::new("kill")
        .args([signal, &child.id().to_string()])
        .status()
        .expect("sinyal gönderilmeli");
    assert!(status.success(), "sinyal gönderilemedi: {signal}");
}

fn wait_child(child: &mut Child, timeout: Duration) -> (i32, String, String) {
    let started = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                let mut stdout = String::new();
                let mut stderr = String::new();
                if let Some(mut out) = child.stdout.take() {
                    let _ = out.read_to_string(&mut stdout);
                }
                if let Some(mut err) = child.stderr.take() {
                    let _ = err.read_to_string(&mut stderr);
                }
                return (status.code().unwrap_or(-1), stdout, stderr);
            }
            Ok(None) if started.elapsed() < timeout => {
                thread::sleep(Duration::from_millis(30));
            }
            Ok(None) => {
                let _ = child.kill();
                let _ = child.wait();
                panic!("CLI zamanında sonlanmadı");
            }
            Err(err) => panic!("CLI beklenemedi: {err}"),
        }
    }
}

fn parse_report(stdout: &str) -> Value {
    serde_json::from_str(stdout).unwrap_or_else(|_| {
        panic!("CLI JSON üretmedi: {stdout}");
    })
}

fn run_signal_case(name: &str, signal: &str) {
    let mock = MockModel::spawn(
        8_000,
        text_chat("bu yanıt iptalden sonra gelmemeli"),
        text_chat("ikinci tur olmamalı"),
    );
    let project = temp_root(&format!("{name}-project"));
    let memory = temp_root(&format!("{name}-memory"));
    let mut child = spawn_cli(&project, &memory, &mock.models_config, &[]);
    mock.wait_for_chat(Duration::from_secs(8));
    send_signal(&child, signal);
    let hits_at_signal = mock.chat_hits();
    let (code, stdout, stderr) = wait_child(&mut child, Duration::from_secs(8));
    let report = parse_report(&stdout);
    assert_eq!(
        report["status"], "Cancelled",
        "status={:?} code={code} stderr={stderr} stdout={stdout}",
        report["status"]
    );
    assert_eq!(mock.chat_hits(), hits_at_signal);
    assert_eq!(mock.chat_hits(), 1);
    let tools = report["tool_results"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    assert!(
        tools.is_empty(),
        "sinyal sonrası araç çağrısı olmamalı: {tools:?}"
    );
    assert_ne!(code, 143, "süreç sinyal ile öldürülmemeli");
}

#[test]
fn cli_sigint_cancels_running_task() {
    run_signal_case("sigint", "-INT");
}

#[test]
fn cli_sigterm_cancels_running_task() {
    run_signal_case("sigterm", "-TERM");
}

#[test]
fn cli_cancel_during_model_request_stops_next_turn() {
    let mock = MockModel::spawn(
        8_000,
        text_chat(
            r#"{"decision":"continue_planning","plan":{"steps":[{"id":"1","description":"bekle"}]}}"#,
        ),
        text_chat("ikinci tur olmamalı"),
    );
    let project = temp_root("model-project");
    let memory = temp_root("model-memory");
    let mut child = spawn_cli(&project, &memory, &mock.models_config, &[]);
    mock.wait_for_chat(Duration::from_secs(8));
    send_signal(&child, "-INT");
    let (code, stdout, stderr) = wait_child(&mut child, Duration::from_secs(8));
    let report = parse_report(&stdout);
    assert_eq!(
        report["status"], "Cancelled",
        "stderr={stderr} stdout={stdout}"
    );
    assert_eq!(mock.chat_hits(), 1);
    assert_eq!(report["model_calls"], 0);
    let _ = code;
}

#[test]
fn cli_cancel_during_tool_execution_reports_handler_behavior() {
    let mock = MockModel::spawn(0, tool_chat(), text_chat("ikinci tur olmamalı"));
    let project = temp_root("tool-project");
    let memory = temp_root("tool-memory");
    let fifo = project.join("hold.fifo");
    let mkfifo = Command::new("mkfifo").arg(&fifo).status().unwrap();
    assert!(mkfifo.success());
    let mut child = spawn_cli(&project, &memory, &mock.models_config, &[]);
    mock.wait_for_chat(Duration::from_secs(8));
    thread::sleep(Duration::from_millis(250));
    send_signal(&child, "-INT");
    let (_code, stdout, stderr) = wait_child(&mut child, Duration::from_secs(8));
    let report = parse_report(&stdout);
    assert_eq!(
        report["status"], "Cancelled",
        "stderr={stderr} stdout={stdout}"
    );
    assert_eq!(mock.chat_hits(), 1);
    let tools = report["tool_results"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    assert!(
        !tools.is_empty(),
        "çalışan araç sonucu raporlanmalı: {stdout}"
    );
    let status = tools[0]["status"].as_str().unwrap_or("");
    assert_eq!(
        status, "cancelled",
        "iptal edilebilir handler iptal edilmeli: {tools:?}"
    );
    assert!(
        tools[0].get("handler_invoked").is_some(),
        "CLI tool_results handler_invoked alanını raporlamalı: {tools:?}"
    );
    assert_eq!(
        tools[0]["handler_invoked"], true,
        "iptal edilen araç çağrısında handler çağrılmış olmalı: {tools:?}"
    );
}

#[test]
fn cli_task_timeout_stops_without_new_calls() {
    let mock = MockModel::spawn(
        5_000,
        text_chat("zaman aşımından sonra gelmemeli"),
        text_chat("ikinci tur olmamalı"),
    );
    let project = temp_root("timeout-project");
    let memory = temp_root("timeout-memory");
    let mut child = spawn_cli(
        &project,
        &memory,
        &mock.models_config,
        &[("MARATON_TASK_TIMEOUT_MS", "400")],
    );
    let (code, stdout, stderr) = wait_child(&mut child, Duration::from_secs(8));
    let report = parse_report(&stdout);
    assert_eq!(
        report["status"], "Failed",
        "stderr={stderr} stdout={stdout}"
    );
    assert_ne!(report["status"], "Cancelled");
    let error = report["error"].as_str().unwrap_or("");
    assert!(
        error.contains("zaman"),
        "timeout hatası beklenir: {error} stderr={stderr}"
    );
    assert!(mock.chat_hits() <= 1);
    assert_eq!(code, 1);
}

#[test]
fn parallel_models_temp_roots_are_unique() {
    let rounds = 4000;
    let threads = 5;
    for round in 0..rounds {
        let barrier = Arc::new(Barrier::new(threads));
        let paths = Arc::new(Mutex::new(Vec::new()));
        let handles: Vec<_> = (0..threads)
            .map(|_| {
                let barrier = Arc::clone(&barrier);
                let paths = Arc::clone(&paths);
                thread::spawn(move || {
                    barrier.wait();
                    let path = temp_root("models");
                    paths.lock().expect("yol listesi").push(path);
                })
            })
            .collect();
        for handle in handles {
            handle.join().expect("iş parçacığı");
        }
        let created = paths.lock().expect("yol listesi").clone();
        let unique: HashSet<_> = created.iter().cloned().collect();
        for path in &unique {
            let _ = fs::remove_dir_all(path);
        }
        assert_eq!(
            unique.len(),
            created.len(),
            "paralel models temp_root çakıştı: round={round} paths={created:?}"
        );
    }
}
