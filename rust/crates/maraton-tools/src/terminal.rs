use crate::cancel::ExecutionCancel;
use crate::os_scope::{redact_secrets, ProjectScope};
use chrono::{SecondsFormat, Utc};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::io::{AsyncRead, AsyncReadExt};
use tokio::process::{Child, Command};

pub const DEFAULT_OUTPUT_LIMIT: usize = 64 * 1024;
pub const MAX_OUTPUT_LIMIT: usize = 256 * 1024;
pub const MAX_TIMEOUT_MS: u64 = 7_000;
pub const TRUSTED_BIN_DIRS: [&str; 4] = ["/usr/bin", "/bin", "/usr/sbin", "/sbin"];
const TRUSTED_CANONICAL_PREFIXES: [&str; 8] = [
    "/usr/bin",
    "/bin",
    "/usr/sbin",
    "/sbin",
    "/usr/lib",
    "/lib",
    "/usr/libexec",
    "/libexec",
];

pub const OBSERVATION_EXECUTABLES: [&str; 20] = [
    "pwd", "ls", "cat", "find", "stat", "file", "which", "whereis", "uname", "whoami", "id",
    "date", "df", "free", "uptime", "ps", "lscpu", "lsblk", "ip", "ss",
];

const PATH_SCOPED: [&str; 5] = ["ls", "cat", "find", "stat", "file"];
const BLOCKED_EXECUTABLES: [&str; 8] = ["sh", "bash", "dash", "zsh", "csh", "ksh", "fish", "sudo"];
const FIND_BLOCKED_FLAGS: [&str; 8] = [
    "-exec", "-execdir", "-ok", "-okdir", "-delete", "-fprint", "-fprintf", "-fls",
];

#[derive(Debug, Clone)]
pub struct CommandRequest {
    pub executable: String,
    pub argv: Vec<String>,
    pub working_directory: Option<String>,
    pub environment: HashMap<String, String>,
    pub timeout: Duration,
    pub output_limit: usize,
    pub operation_id: String,
}

#[derive(Debug, Clone)]
pub struct CommandOutcome {
    pub ok: bool,
    pub executable: String,
    pub resolved_path: Option<String>,
    pub argv: Vec<String>,
    pub exit_code: i64,
    pub stdout: String,
    pub stderr: String,
    pub stdout_truncated: bool,
    pub stderr_truncated: bool,
    pub duration_ms: u64,
    pub pid: i64,
    pub error_category: String,
    pub timed_out: bool,
    pub cancelled: bool,
    pub termination: String,
    pub started_at: String,
    pub finished_at: String,
}

impl CommandOutcome {
    pub fn to_json(&self) -> Value {
        json!({
            "ok": self.ok,
            "executable": self.executable,
            "resolved_path": self.resolved_path,
            "argv": self.argv,
            "exit_code": self.exit_code,
            "stdout": self.stdout,
            "stderr": self.stderr,
            "stdout_truncated": self.stdout_truncated,
            "stderr_truncated": self.stderr_truncated,
            "duration_ms": self.duration_ms,
            "pid": self.pid,
            "error_category": self.error_category,
            "timed_out": self.timed_out,
            "cancelled": self.cancelled,
            "termination": self.termination,
            "started_at": self.started_at,
            "finished_at": self.finished_at,
        })
    }
}

#[derive(Clone)]
pub struct TerminalRuntime {
    pub scope: ProjectScope,
    extra_executables: HashMap<String, PathBuf>,
    outcomes: Arc<Mutex<HashMap<String, CommandOutcome>>>,
}

struct ProcessGroupGuard {
    pid: i64,
    armed: bool,
}

impl ProcessGroupGuard {
    fn new(pid: i64) -> Self {
        Self {
            pid,
            armed: pid > 0,
        }
    }

    fn disarm(&mut self) {
        self.armed = false;
    }
}

impl Drop for ProcessGroupGuard {
    fn drop(&mut self) {
        if self.armed {
            kill_group(self.pid, libc::SIGKILL);
        }
    }
}

impl TerminalRuntime {
    pub fn new(scope: ProjectScope) -> Self {
        Self {
            scope,
            extra_executables: HashMap::new(),
            outcomes: Arc::new(Mutex::new(HashMap::new())),
        }
    }

    pub fn recorded_outcome(&self, operation_id: &str) -> Option<CommandOutcome> {
        self.outcomes
            .lock()
            .ok()
            .and_then(|store| store.get(operation_id).cloned())
    }

    fn remember_outcome(&self, operation_id: &str, outcome: &CommandOutcome) {
        if let Ok(mut store) = self.outcomes.lock() {
            store.insert(operation_id.to_string(), outcome.clone());
        }
    }

    pub fn allow_test_executable(&mut self, name: &str, path: PathBuf) {
        if name.starts_with("maraton-test-") {
            self.extra_executables.insert(name.to_string(), path);
        }
    }

    pub fn locate_trusted_executable(&self, name: &str) -> Result<PathBuf, String> {
        validate_executable_name(name)?;
        if let Some(path) = self.extra_executables.get(name) {
            if path.is_file() {
                return Ok(path.clone());
            }
            return Err("executable_not_found".into());
        }
        for dir in TRUSTED_BIN_DIRS {
            let candidate = Path::new(dir).join(name);
            if candidate.is_file() {
                let canonical = fs::canonicalize(&candidate).map_err(|err| err.to_string())?;
                if trusted_canonical(&canonical) {
                    return Ok(canonical);
                }
                return Err("executable_path_untrusted".into());
            }
        }
        Err("executable_not_found".into())
    }

    pub fn resolve_executable(&self, name: &str) -> Result<PathBuf, String> {
        validate_executable_name(name)?;
        if self.extra_executables.contains_key(name) {
            return self.locate_trusted_executable(name);
        }
        if !OBSERVATION_EXECUTABLES.contains(&name) {
            return Err("executable_not_allowed".into());
        }
        self.locate_trusted_executable(name)
    }

    pub fn discover_executable(&self, name: &str) -> Value {
        match self.locate_trusted_executable(name) {
            Ok(path) => {
                let version = if OBSERVATION_EXECUTABLES.contains(&name)
                    || name.starts_with("maraton-test-")
                {
                    read_version(&path)
                } else {
                    Value::Null
                };
                json!({
                    "found": true,
                    "name": name,
                    "path": path,
                    "version": version,
                    "run_allowed": OBSERVATION_EXECUTABLES.contains(&name)
                        || name.starts_with("maraton-test-"),
                })
            }
            Err(reason) => json!({
                "found": false,
                "name": name,
                "path": Value::Null,
                "version": Value::Null,
                "run_allowed": false,
                "reason": reason,
            }),
        }
    }

    pub async fn run(
        &self,
        request: CommandRequest,
        cancel: &ExecutionCancel,
    ) -> Result<CommandOutcome, String> {
        if cancel.is_cancelled() {
            return Err("cancelled".into());
        }
        let resolved = self.resolve_executable(&request.executable)?;
        let argv = validate_argv(&request.executable, &request.argv, &self.scope)?;
        let cwd = self
            .scope
            .resolve_cwd(request.working_directory.as_deref())?;
        let timeout = request.timeout.min(Duration::from_millis(MAX_TIMEOUT_MS));
        let limit = request.output_limit.clamp(1, MAX_OUTPUT_LIMIT);
        let started = Instant::now();
        let started_at = Utc::now().to_rfc3339_opts(SecondsFormat::Millis, true);
        let mut command = Command::new(&resolved);
        command
            .args(&argv)
            .current_dir(&cwd)
            .env_clear()
            .env("PATH", TRUSTED_BIN_DIRS.join(":"))
            .env("LANG", "C")
            .env("LC_ALL", "C")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        for (key, value) in &request.environment {
            if allowed_env_key(key) {
                command.env(key, value);
            } else {
                return Err("environment_key_rejected".into());
            }
        }
        // SAFETY: `pre_exec` yeni süreçte çalışır. `setpgid(0, 0)` child'ı kendi
        // süreç grubunun lideri yapar; timeout/iptalde grup birlikte sonlandırılır.
        unsafe {
            command.pre_exec(|| {
                if libc::setpgid(0, 0) != 0 {
                    return Err(std::io::Error::last_os_error());
                }
                Ok(())
            });
        }
        let mut child = command.spawn().map_err(|err| err.to_string())?;
        let pid = child.id().unwrap_or(0) as i64;
        let mut guard = ProcessGroupGuard::new(pid);
        let stdout = child.stdout.take();
        let stderr = child.stderr.take();
        let stdout_task = tokio::spawn(read_limited(stdout, limit));
        let stderr_task = tokio::spawn(read_limited(stderr, limit));

        let remaining = timeout.saturating_sub(started.elapsed());
        let timeout_sleep = tokio::time::sleep(remaining);
        tokio::pin!(timeout_sleep);
        let finished = tokio::select! {
            biased;
            _ = cancel.cancelled() => WaitEnd::Cancelled,
            _ = &mut timeout_sleep => WaitEnd::TimedOut,
            status = child.wait() => WaitEnd::Exited(status.map_err(|err| err.to_string())?),
        };

        match finished {
            WaitEnd::Exited(status) => {
                guard.disarm();
                let (stdout, stdout_truncated) = join_output(stdout_task).await;
                let (stderr, stderr_truncated) = join_output(stderr_task).await;
                let elapsed = started.elapsed();
                let over_budget = elapsed > timeout;
                let code = status.code().unwrap_or(-1) as i64;
                let outcome = CommandOutcome {
                    ok: status.success() && !over_budget,
                    executable: request.executable,
                    resolved_path: Some(resolved.display().to_string()),
                    argv,
                    exit_code: if over_budget { -1 } else { code },
                    stdout: redact_secrets(&stdout),
                    stderr: redact_secrets(&stderr),
                    stdout_truncated,
                    stderr_truncated,
                    duration_ms: elapsed.as_millis() as u64,
                    pid,
                    error_category: if over_budget {
                        "timeout".into()
                    } else if status.success() {
                        String::new()
                    } else {
                        "nonzero_exit".into()
                    },
                    timed_out: over_budget,
                    cancelled: false,
                    termination: if over_budget {
                        "timed_out".into()
                    } else {
                        "exited".into()
                    },
                    started_at,
                    finished_at: Utc::now().to_rfc3339_opts(SecondsFormat::Millis, true),
                };
                self.remember_outcome(&request.operation_id, &outcome);
                Ok(outcome)
            }
            WaitEnd::TimedOut | WaitEnd::Cancelled => {
                let cancelled = matches!(finished, WaitEnd::Cancelled);
                let termination = terminate_group(pid, &mut child).await;
                let (stdout, stdout_truncated) = join_output(stdout_task).await;
                let (stderr, stderr_truncated) = join_output(stderr_task).await;
                if termination != "uncertain" {
                    guard.disarm();
                }
                let uncertain = termination == "uncertain";
                let outcome = CommandOutcome {
                    ok: false,
                    executable: request.executable,
                    resolved_path: Some(resolved.display().to_string()),
                    argv,
                    exit_code: -1,
                    stdout: redact_secrets(&stdout),
                    stderr: redact_secrets(&stderr),
                    stdout_truncated,
                    stderr_truncated,
                    duration_ms: started.elapsed().as_millis() as u64,
                    pid,
                    error_category: if uncertain {
                        "termination_uncertain".into()
                    } else if cancelled {
                        "cancelled".into()
                    } else {
                        "timeout".into()
                    },
                    timed_out: !cancelled && !uncertain,
                    cancelled: cancelled && !uncertain,
                    termination,
                    started_at,
                    finished_at: Utc::now().to_rfc3339_opts(SecondsFormat::Millis, true),
                };
                self.remember_outcome(&request.operation_id, &outcome);
                Ok(outcome)
            }
        }
    }
}

enum WaitEnd {
    Exited(std::process::ExitStatus),
    TimedOut,
    Cancelled,
}

pub fn classify_termination(still_running: bool, timed_out: bool, cancelled: bool) -> &'static str {
    if still_running {
        "uncertain"
    } else if timed_out {
        "timed_out"
    } else if cancelled {
        "cancelled"
    } else {
        "exited"
    }
}

fn validate_executable_name(name: &str) -> Result<(), String> {
    if name.trim().is_empty() || name.contains('\0') {
        return Err("invalid_executable".into());
    }
    if name.contains('/') || name.contains('\\') || name.contains("..") {
        return Err("executable_path_rejected".into());
    }
    if BLOCKED_EXECUTABLES.contains(&name) {
        return Err("shell_executable_rejected".into());
    }
    if name.chars().any(|ch| {
        matches!(
            ch,
            ';' | '|' | '&' | '$' | '`' | '\n' | ' ' | '>' | '<' | '(' | ')'
        )
    }) {
        return Err("shell_injection_rejected".into());
    }
    Ok(())
}

fn validate_argv(
    executable: &str,
    argv: &[String],
    scope: &ProjectScope,
) -> Result<Vec<String>, String> {
    if argv.len() > 64 {
        return Err("argv_too_long".into());
    }
    for arg in argv {
        if arg.contains('\0') {
            return Err("invalid_argv".into());
        }
        if arg.len() > 4096 {
            return Err("argv_too_long".into());
        }
        if arg.contains("-c") && BLOCKED_EXECUTABLES.contains(&executable) {
            return Err("shell_injection_rejected".into());
        }
    }
    if executable == "ip"
        && argv.iter().any(|arg| {
            matches!(
                arg.as_str(),
                "add" | "del" | "delete" | "change" | "replace" | "flush" | "set"
            )
        })
    {
        return Err("mutating_argv_rejected".into());
    }
    let mut prepared = argv.to_vec();
    if executable == "find" {
        if argv.iter().any(|arg| {
            FIND_BLOCKED_FLAGS.contains(&arg.as_str()) || arg == "-L" || arg == "-follow"
        }) {
            return Err("find_flag_rejected".into());
        }
        if !prepared.iter().any(|arg| !arg.starts_with('-')) {
            prepared.insert(0, ".".into());
        }
        if !prepared.iter().any(|arg| arg == "-maxdepth") {
            let insert_at = prepared
                .iter()
                .position(|arg| !arg.starts_with('-'))
                .map(|index| index + 1)
                .unwrap_or(prepared.len());
            prepared.insert(insert_at, "-maxdepth".into());
            prepared.insert(insert_at + 1, "8".into());
        }
    }
    if PATH_SCOPED.contains(&executable) {
        let mut seen_path = false;
        let mut skip_next = false;
        for arg in &prepared {
            if skip_next {
                skip_next = false;
                continue;
            }
            if arg.starts_with('-') {
                if matches!(
                    arg.as_str(),
                    "-name" | "-iname" | "-path" | "-type" | "-maxdepth" | "-mindepth"
                ) {
                    skip_next = true;
                }
                continue;
            }
            if executable == "find" && seen_path {
                continue;
            }
            if scope.resolve_existing(arg).is_err() {
                scope.resolve_for_write(arg)?;
            }
            seen_path = true;
        }
        if executable == "find" && !seen_path {
            scope.resolve_existing(".")?;
        }
    }
    Ok(prepared)
}

fn allowed_env_key(key: &str) -> bool {
    matches!(key, "LANG" | "LC_ALL" | "LC_CTYPE")
}

fn trusted_canonical(path: &Path) -> bool {
    TRUSTED_CANONICAL_PREFIXES.iter().any(|dir| {
        fs::canonicalize(dir)
            .ok()
            .is_some_and(|trusted| path == trusted || path.starts_with(&trusted))
    })
}

fn read_version(path: &Path) -> Value {
    let mut child = match std::process::Command::new(path)
        .arg("--version")
        .env_clear()
        .env("PATH", TRUSTED_BIN_DIRS.join(":"))
        .env("LANG", "C")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
    {
        Ok(child) => child,
        Err(_) => return Value::Null,
    };
    let mut stdout = child.stdout.take();
    let started = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(_)) => {
                let mut buf = Vec::new();
                if let Some(out) = stdout.as_mut() {
                    let _ = std::io::Read::read_to_end(out, &mut buf);
                }
                let text = String::from_utf8_lossy(&buf);
                let line = text.lines().next().unwrap_or("").trim();
                return if line.is_empty() {
                    Value::Null
                } else {
                    json!(line.chars().take(200).collect::<String>())
                };
            }
            Ok(None) if started.elapsed() > Duration::from_secs(1) => {
                let _ = child.kill();
                let _ = child.wait();
                return Value::Null;
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(20)),
            Err(_) => return Value::Null,
        }
    }
}

async fn read_limited<R: AsyncRead + Unpin>(reader: Option<R>, limit: usize) -> (String, bool) {
    let Some(mut reader) = reader else {
        return (String::new(), false);
    };
    let mut buf = Vec::new();
    let mut tmp = [0u8; 4096];
    let mut truncated = false;
    loop {
        match reader.read(&mut tmp).await {
            Ok(0) => break,
            Ok(n) => {
                if buf.len() >= limit {
                    truncated = true;
                    continue;
                }
                let remain = limit - buf.len();
                if n > remain {
                    buf.extend_from_slice(&tmp[..remain]);
                    truncated = true;
                } else {
                    buf.extend_from_slice(&tmp[..n]);
                }
            }
            Err(_) => break,
        }
    }
    (String::from_utf8_lossy(&buf).into_owned(), truncated)
}

async fn join_output(task: tokio::task::JoinHandle<(String, bool)>) -> (String, bool) {
    task.await.unwrap_or((String::new(), false))
}

async fn terminate_group(pid: i64, child: &mut Child) -> String {
    if pid <= 0 {
        return "uncertain".into();
    }
    kill_group(pid, libc::SIGTERM);
    if wait_child(child, Duration::from_millis(200)).await && !group_alive(pid) {
        return classify_termination(false, true, false).to_string();
    }
    kill_group(pid, libc::SIGKILL);
    let reaped = wait_child(child, Duration::from_millis(200)).await;
    classify_termination(!reaped || group_alive(pid), true, false).to_string()
}

async fn wait_child(child: &mut Child, timeout: Duration) -> bool {
    tokio::time::timeout(timeout, child.wait()).await.is_ok()
}

fn kill_group(pid: i64, signal: i32) {
    if pid <= 0 {
        return;
    }
    // SAFETY: negatif pid, `setpgid` ile oluşturulan süreç grubuna sinyal gönderir.
    unsafe {
        libc::kill(-(pid as i32), signal);
    }
}

fn process_alive(pid: i64) -> bool {
    Path::new(&format!("/proc/{pid}")).exists()
}

fn group_alive(pgid: i64) -> bool {
    if process_alive(pgid) {
        if let Ok(stat) = fs::read_to_string(format!("/proc/{pgid}/stat")) {
            if let Some(state) = stat
                .split(')')
                .nth(1)
                .and_then(|rest| rest.split_whitespace().next())
            {
                if state != "Z" {
                    return true;
                }
            } else {
                return true;
            }
        } else {
            return true;
        }
    }
    let Ok(entries) = fs::read_dir("/proc") else {
        return process_alive(pgid);
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(pid) = name
            .to_str()
            .filter(|value| value.chars().all(|ch| ch.is_ascii_digit()))
        else {
            continue;
        };
        let Ok(stat) = fs::read_to_string(format!("/proc/{pid}/stat")) else {
            continue;
        };
        let Some(rest) = stat.rsplit(')').next() else {
            continue;
        };
        let parts: Vec<&str> = rest.split_whitespace().collect();
        // /proc/pid/stat: state ppid pgrp ...
        if parts.get(2).copied() == Some(pgid.to_string().as_str()) && parts.first() != Some(&"Z") {
            return true;
        }
    }
    false
}
