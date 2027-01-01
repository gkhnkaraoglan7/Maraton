use serde_json::Value;
use std::collections::HashSet;
use std::fs;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Barrier, Mutex};
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

struct MockModel {
    stop: Arc<AtomicBool>,
    port: u16,
    models_config: PathBuf,
}

impl MockModel {
    fn spawn(answer: &str) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").expect("geçici loopback portu bağlanmalı");
        listener.set_nonblocking(true).unwrap();
        let port = listener.local_addr().unwrap().port();
        let models_config = write_test_models_config(port);
        let stop = Arc::new(AtomicBool::new(false));
        let stop_flag = Arc::clone(&stop);
        let answer = answer.to_string();
        thread::spawn(move || {
            while !stop_flag.load(Ordering::SeqCst) {
                match listener.accept() {
                    Ok((stream, _)) => {
                        let answer = answer.clone();
                        thread::spawn(move || handle_client(stream, &answer));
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
            stop,
            port,
            models_config,
        }
    }
}

impl Drop for MockModel {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        let _ = TcpStream::connect(("127.0.0.1", self.port));
        thread::sleep(Duration::from_millis(40));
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

fn handle_client(mut stream: TcpStream, answer: &str) {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
    let mut raw = Vec::new();
    let mut buf = [0u8; 4096];
    loop {
        match stream.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => {
                raw.extend_from_slice(&buf[..n]);
                if raw.windows(4).any(|window| window == b"\r\n\r\n") {
                    break;
                }
            }
            Err(_) => break,
        }
    }
    let text = String::from_utf8_lossy(&raw);
    let request_line = text.lines().next().unwrap_or("");
    let body = if request_line.starts_with("GET /health") {
        r#"{"status":"ok"}"#.to_string()
    } else if request_line.contains("/models") {
        r#"{"data":[{"id":"Qwen3.5-9B"}]}"#.to_string()
    } else if request_line.starts_with("GET /props") {
        r#"{"n_ctx":10240}"#.to_string()
    } else if request_line.starts_with("POST /apply-template") {
        r#"{"prompt":"verify"}"#.to_string()
    } else if request_line.starts_with("POST /tokenize") {
        r#"{"tokens":[1,2,3]}"#.to_string()
    } else if request_line.contains("/chat/completions") {
        serde_json::json!({
            "id": "req-verify",
            "model": "Qwen3.5-9B",
            "choices": [{
                "message": {"role": "assistant", "content": answer},
                "finish_reason": "stop"
            }],
            "usage": {"prompt_tokens": 8, "completion_tokens": 4, "total_tokens": 12}
        })
        .to_string()
    } else {
        r#"{"error":"missing"}"#.to_string()
    };
    let response = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    let _ = stream.write_all(response.as_bytes());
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
            "maraton-cli-verify-{name}-{}-{nanos}-{seq}",
            std::process::id()
        ));
        match fs::create_dir(&root) {
            Ok(()) => return root,
            Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(err) => panic!("geçici dizin oluşturulamadı {}: {err}", root.display()),
        }
    }
}

fn disk_sha256(path: &Path) -> String {
    let output = Command::new("sha256sum").arg(path).output().unwrap();
    String::from_utf8_lossy(&output.stdout)
        .split_whitespace()
        .next()
        .unwrap()
        .to_string()
}

fn run_cli(args: &[&str]) -> (i32, String, String) {
    run_cli_with_models(None, args)
}

fn run_cli_with_models(models_config: Option<&Path>, args: &[&str]) -> (i32, String, String) {
    let mut command = Command::new(env!("CARGO_BIN_EXE_maraton"));
    command
        .args(args)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if let Some(path) = models_config {
        command.env("MARATON_MODELS_CONFIG", path);
    }
    let output = command.output().expect("maraton CLI çalışmalı");
    (
        output.status.code().unwrap_or(-1),
        String::from_utf8_lossy(&output.stdout).into_owned(),
        String::from_utf8_lossy(&output.stderr).into_owned(),
    )
}

#[test]
fn cli_help_lists_file_verification_flags() {
    let (code, stdout, _) = run_cli(&["--help"]);
    assert_eq!(code, 0);
    assert!(stdout.contains("--verify-file"));
    assert!(stdout.contains("--verify-sha256"));
}

#[test]
fn cli_requires_verify_file_and_hash_together() {
    let project = temp_root("pair-project");
    let memory = temp_root("pair-memory");
    let (code, _, stderr) = run_cli(&[
        "--goal",
        "doğrula",
        "--project",
        project.to_str().unwrap(),
        "--memory",
        memory.to_str().unwrap(),
        "--verify-file",
        "note.txt",
    ]);
    assert_eq!(code, 64);
    assert!(
        stderr.contains("birlikte") || stderr.contains("--verify-sha256"),
        "eşleşmeyen parametre reddedilmeli: {stderr}"
    );
}

#[test]
fn cli_rejects_invalid_sha256_and_unsafe_paths() {
    let project = temp_root("unsafe-project");
    let memory = temp_root("unsafe-memory");
    fs::write(project.join("note.txt"), "içerik").unwrap();
    let (_, _, bad_hash) = run_cli(&[
        "--goal",
        "doğrula",
        "--project",
        project.to_str().unwrap(),
        "--memory",
        memory.to_str().unwrap(),
        "--verify-file",
        "note.txt",
        "--verify-sha256",
        "not-a-hash",
    ]);
    assert!(
        bad_hash.to_ascii_lowercase().contains("sha") || bad_hash.contains("hash"),
        "geçersiz hash reddedilmeli: {bad_hash}"
    );
    let (_, _, traversal) = run_cli(&[
        "--goal",
        "doğrula",
        "--project",
        project.to_str().unwrap(),
        "--memory",
        memory.to_str().unwrap(),
        "--verify-file",
        "../note.txt",
        "--verify-sha256",
        &disk_sha256(&project.join("note.txt")),
    ]);
    assert!(
        traversal.contains("traversal")
            || traversal.contains("..")
            || traversal.contains("reddedildi"),
        "path traversal reddedilmeli: {traversal}"
    );
    let (_, _, absolute) = run_cli(&[
        "--goal",
        "doğrula",
        "--project",
        project.to_str().unwrap(),
        "--memory",
        memory.to_str().unwrap(),
        "--verify-file",
        project.join("note.txt").to_str().unwrap(),
        "--verify-sha256",
        &disk_sha256(&project.join("note.txt")),
    ]);
    assert!(
        absolute.contains("mutlak") || absolute.contains("reddedildi"),
        "mutlak path reddedilmeli: {absolute}"
    );
    std::os::unix::fs::symlink(project.join("note.txt"), project.join("link.txt")).unwrap();
    let (_, _, symlink) = run_cli(&[
        "--goal",
        "doğrula",
        "--project",
        project.to_str().unwrap(),
        "--memory",
        memory.to_str().unwrap(),
        "--verify-file",
        "link.txt",
        "--verify-sha256",
        &disk_sha256(&project.join("note.txt")),
    ]);
    assert!(
        symlink.contains("symlink") || symlink.contains("reddedildi"),
        "symlink reddedilmeli: {symlink}"
    );
}

#[test]
fn cli_json_reports_verified_and_insufficient_evidence() {
    let mock = MockModel::spawn("nihai cevap");
    let project = temp_root("json-project");
    let memory = temp_root("json-memory");
    fs::write(project.join("note.txt"), "cli disk içeriği").unwrap();
    let digest = disk_sha256(&project.join("note.txt"));

    let (code, stdout, stderr) = run_cli_with_models(
        Some(&mock.models_config),
        &[
            "--goal",
            "dosyayı doğrula",
            "--project",
            project.to_str().unwrap(),
            "--memory",
            memory.to_str().unwrap(),
            "--verify-file",
            "note.txt",
            "--verify-sha256",
            &digest,
        ],
    );
    let report: Value = serde_json::from_str(&stdout)
        .unwrap_or_else(|_| panic!("JSON yok code={code} stderr={stderr} stdout={stdout}"));
    assert_eq!(code, 0);
    assert_eq!(report["status"], "Completed");
    assert_eq!(report["verification_status"], "Verified");
    assert_eq!(report["verified_success"], true);
    assert_eq!(report["real_success"], true);

    let project2 = temp_root("json-norule-project");
    let memory2 = temp_root("json-norule-memory");
    fs::write(project2.join("note.txt"), "cli disk içeriği").unwrap();
    let (code, stdout, stderr) = run_cli_with_models(
        Some(&mock.models_config),
        &[
            "--goal",
            "kural yok",
            "--project",
            project2.to_str().unwrap(),
            "--memory",
            memory2.to_str().unwrap(),
        ],
    );
    let report: Value = serde_json::from_str(&stdout)
        .unwrap_or_else(|_| panic!("JSON yok stderr={stderr} stdout={stdout}"));
    assert_eq!(code, 2);
    assert_eq!(report["status"], "Completed");
    assert_eq!(report["verified_success"], false);
    assert_eq!(report["real_success"], false);
    assert_eq!(report["verification_status"], "InsufficientEvidence");

    let project3 = temp_root("json-badhash-project");
    let memory3 = temp_root("json-badhash-memory");
    fs::write(project3.join("note.txt"), "cli disk içeriği").unwrap();
    let (code, stdout, stderr) = run_cli_with_models(
        Some(&mock.models_config),
        &[
            "--goal",
            "yanlış hash",
            "--project",
            project3.to_str().unwrap(),
            "--memory",
            memory3.to_str().unwrap(),
            "--verify-file",
            "note.txt",
            "--verify-sha256",
            "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
        ],
    );
    let report: Value = serde_json::from_str(&stdout)
        .unwrap_or_else(|_| panic!("JSON yok stderr={stderr} stdout={stdout}"));
    assert_eq!(code, 2);
    assert_eq!(report["status"], "Completed");
    assert_eq!(report["verified_success"], false);
    assert_eq!(report["verification_status"], "Failed");
    let _ = mock;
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
