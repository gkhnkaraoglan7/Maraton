use maraton_core::{
    default_memory_root, default_project_root, finish_worker_job, take_next_queued_job,
    MaratonCore, TaskStatus,
};
use maraton_model::CancellationToken;
use maraton_verification::{VerificationRule, VerificationStatus};
use serde_json::json;
use std::collections::HashSet;
use std::env;
use std::io::{self, BufRead, IsTerminal, Write};
use std::path::PathBuf;
use std::process::ExitCode;

#[tokio::main]
async fn main() -> ExitCode {
    match run().await {
        Ok(code) => code,
        Err(message) => {
            eprintln!("{message}");
            if is_model_unavailable(&message) {
                ExitCode::from(2)
            } else {
                ExitCode::from(64)
            }
        }
    }
}

async fn run() -> Result<ExitCode, String> {
    let mut args = env::args().skip(1);
    let mut project = default_project_root();
    let mut memory = default_memory_root();
    let mut goal = None;
    let mut permissions = HashSet::new();
    let mut grant_tools = Vec::new();
    let mut approve_id = None;
    let mut verify_rules = Vec::new();
    let mut pending_verify_file = None;
    let mut worker_once = false;
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--worker-once" => {
                worker_once = true;
            }
            "--project" => {
                project = PathBuf::from(args.next().ok_or("--project değeri gerekli")?);
            }
            "--memory" => {
                memory = PathBuf::from(args.next().ok_or("--memory değeri gerekli")?);
            }
            "--goal" => {
                goal = Some(args.next().ok_or("--goal değeri gerekli")?);
            }
            "--permission" => {
                permissions.insert(args.next().ok_or("--permission değeri gerekli")?);
            }
            "--grant-tool" => {
                grant_tools.push(args.next().ok_or("--grant-tool değeri gerekli")?);
            }
            "--approve" => {
                approve_id = Some(args.next().ok_or("--approve değeri gerekli")?);
            }
            "--verify-file" => {
                if pending_verify_file.is_some() {
                    return Err("--verify-file ve --verify-sha256 birlikte verilmelidir".into());
                }
                pending_verify_file = Some(args.next().ok_or("--verify-file değeri gerekli")?);
            }
            "--verify-sha256" => {
                let Some(relative_path) = pending_verify_file.take() else {
                    return Err("--verify-file ve --verify-sha256 birlikte verilmelidir".into());
                };
                let digest = args.next().ok_or("--verify-sha256 değeri gerekli")?;
                verify_rules.push(parse_file_verify_rule(&relative_path, &digest)?);
            }
            "--verify-command-exit" => {
                let raw = args.next().ok_or("--verify-command-exit değeri gerekli")?;
                let expected_exit_code = raw
                    .parse::<i32>()
                    .map_err(|_| "--verify-command-exit tamsayı olmalıdır".to_string())?;
                verify_rules.push(VerificationRule::CommandOutput {
                    expected_exit_code,
                    stdout_contains: None,
                });
            }
            "--verify-command-stdout" => {
                let stdout_contains = args
                    .next()
                    .ok_or("--verify-command-stdout değeri gerekli")?;
                if stdout_contains.trim().is_empty() {
                    return Err("--verify-command-stdout boş olamaz".into());
                }
                let expected_exit_code =
                    match verify_rules.last() {
                        Some(VerificationRule::CommandOutput {
                            expected_exit_code, ..
                        }) => *expected_exit_code,
                        _ => return Err(
                            "--verify-command-stdout için önce --verify-command-exit verilmelidir"
                                .into(),
                        ),
                    };
                verify_rules.pop();
                verify_rules.push(VerificationRule::CommandOutput {
                    expected_exit_code,
                    stdout_contains: Some(stdout_contains),
                });
            }
            "--verify-url" => {
                let expected_url = args.next().ok_or("--verify-url değeri gerekli")?;
                if expected_url.trim().is_empty() {
                    return Err("--verify-url boş olamaz".into());
                }
                verify_rules.push(VerificationRule::BrowserSnapshot { expected_url });
            }
            "--verify-window" => {
                let expected_window = args.next().ok_or("--verify-window değeri gerekli")?;
                if expected_window.trim().is_empty() {
                    return Err("--verify-window boş olamaz".into());
                }
                verify_rules.push(VerificationRule::GuiState { expected_window });
            }
            "--help" | "-h" => {
                println!(
                    "maraton --goal <hedef> [--project <kök>] [--memory <kök>] [--permission observe] [--grant-tool fs.write_file] [--approve <approval_id>] [--worker-once] [--verify-file <göreli-yol> --verify-sha256 <sha256>] [--verify-command-exit <kod> [--verify-command-stdout <metin>]] [--verify-url <url>] [--verify-window <başlık>]..."
                );
                return Ok(ExitCode::SUCCESS);
            }
            other if goal.is_none() && !other.starts_with('-') => {
                goal = Some(other.to_string());
            }
            other => return Err(format!("bilinmeyen argüman: {other}")),
        }
    }
    if pending_verify_file.is_some() {
        return Err("--verify-file ve --verify-sha256 birlikte verilmelidir".into());
    }
    let mut worker_job_id = None;
    if worker_once {
        match take_next_queued_job(&memory).map_err(|err| err.to_string())? {
            Some((job_id, queued_goal)) => {
                worker_job_id = Some(job_id);
                if goal
                    .as_ref()
                    .map(|value| value.trim().is_empty())
                    .unwrap_or(true)
                {
                    goal = Some(queued_goal);
                }
            }
            None => {
                println!(
                    "{}",
                    json!({"status": "empty", "worker_once": true, "goal": null})
                );
                return Ok(ExitCode::SUCCESS);
            }
        }
    }
    let Some(goal) = goal.filter(|value| !value.trim().is_empty()) else {
        println!(
            "MARATON üretim CLI. Görev için --goal verin. Karar döngüsü Rust Core ve yerel Qwen3.5-9B üzerindedir."
        );
        return Ok(ExitCode::SUCCESS);
    };
    if permissions.is_empty() {
        permissions.insert("observe".into());
    }
    let mut core =
        MaratonCore::open_with_roots(&project, &memory).map_err(|err| err.to_string())?;
    apply_cli_limits(&mut core)?;
    for tool_id in &grant_tools {
        core.grant_session_tool(tool_id)
            .map_err(|err| err.to_string())?;
        permissions.insert("project".into());
    }
    let cancellation = CancellationToken::new();
    spawn_signal_cancel(cancellation.clone());
    let task_id = core.create_task(goal).map_err(|err| err.to_string())?;
    if !verify_rules.is_empty() {
        core.set_task_verification_rules(&task_id, verify_rules)
            .map_err(|err| err.to_string())?;
    }
    let mut task = match core
        .run_task(&task_id, permissions.clone(), &cancellation)
        .await
    {
        Ok(task) => task,
        Err(err) => {
            let text = err.to_string();
            if is_model_unavailable(&text) {
                return Err(format!("ModelUnavailable: {text}"));
            }
            return Err(text);
        }
    };
    while task.status == TaskStatus::AwaitingApproval {
        let Some(pending) = task.pending_approval_id.clone() else {
            break;
        };
        let accepted = if approve_id.as_deref() == Some(pending.as_str()) {
            true
        } else if io::stdin().is_terminal() {
            eprint!("Onay için approval_id yazın ({pending}): ");
            let _ = io::stderr().flush();
            let mut line = String::new();
            let _ = io::stdin().lock().read_line(&mut line);
            line.trim() == pending
        } else {
            false
        };
        if !accepted {
            break;
        }
        core.approve_task(&task_id, &pending)
            .map_err(|err| err.to_string())?;
        approve_id = None;
        task = match core
            .run_task(&task_id, permissions.clone(), &cancellation)
            .await
        {
            Ok(task) => task,
            Err(err) => {
                let text = err.to_string();
                if is_model_unavailable(&text) {
                    return Err(format!("ModelUnavailable: {text}"));
                }
                return Err(text);
            }
        };
    }
    if let Some(error) = task.error.as_deref() {
        if is_model_unavailable(error) {
            eprintln!("ModelUnavailable: {error}");
        }
    }
    if let Some(job_id) = worker_job_id.as_deref() {
        let job_status = if task.status == TaskStatus::Completed {
            "completed"
        } else {
            "failed"
        };
        finish_worker_job(&memory, job_id, job_status)?;
    }
    let tools = task
        .execution_results
        .iter()
        .map(|item| {
            json!({
                "call_id": item.call_id,
                "tool_id": item.tool_id,
                "status": item.status.as_str(),
                "reason": item.reason,
                "arguments": item.gateway.validated_arguments,
                "execution_performed": item.execution_performed,
                "handler_invoked": item.handler_invoked,
                "output": item.output,
                "error": item.error,
            })
        })
        .collect::<Vec<_>>();
    let second_request_messages = task
        .request_message_history
        .get(1)
        .map(|messages| serde_json::to_value(messages).unwrap_or(json!([])));
    let report = json!({
        "task_id": task.id,
        "status": format!("{:?}", task.status),
        "goal": task.goal,
        "worker_job_id": worker_job_id,
        "model": "Qwen3.5-9B",
        "core_context_limit": core.context_limit(),
        "output_reserve": core.output_reserve(),
        "model_answer": task.final_answer,
        "completion_claim": task.completion_claim,
        "verified_success": task.verified_success,
        "real_success": task.status == TaskStatus::Completed && task.verified_success,
        "pending_approval_id": task.pending_approval_id,
        "user_question": task.user_question,
        "verification_status": task.verification_status,
        "verification_reason": task.verification_reason,
        "model_turns": task.model_turns,
        "model_calls": task.model_calls,
        "decisions": task.step_history,
        "reasoning_present": task.reasoning_present,
        "message_tokens_approx": task.last_request_message_tokens,
        "tool_catalog_tokens_approx": task.last_request_tool_tokens,
        "output_token_limit": task.last_output_reserve,
        "token_estimate_kind": "approximate",
        "token_count_kind": task.token_count_kind,
        "prompt_tokens_budget": task.last_prompt_tokens_budget,
        "last_prompt_tokens_actual": task.last_prompt_tokens,
        "last_completion_tokens_actual": task.last_completion_tokens,
        "memory_hit_ids": task.memory_hit_ids,
        "project_root": core.project_root(),
        "memory_root": core.memory_root(),
        "tool_results": tools,
        "second_request_messages": second_request_messages,
        "started_at": task.started_at,
        "finished_at": task.finished_at,
        "error": task.error,
    });
    println!(
        "{}",
        serde_json::to_string_pretty(&report).unwrap_or_else(|_| "{}".into())
    );
    if task.error.as_deref().is_some_and(is_model_unavailable) {
        Ok(ExitCode::from(2))
    } else if task.status == TaskStatus::Cancelled {
        Ok(ExitCode::from(130))
    } else if task.status == TaskStatus::Failed {
        Ok(ExitCode::from(1))
    } else if task.status == TaskStatus::NeedsUserInput {
        Ok(ExitCode::from(3))
    } else if task.status == TaskStatus::AwaitingApproval {
        Ok(ExitCode::from(4))
    } else if task.verification_status == Some(VerificationStatus::Error) {
        Ok(ExitCode::from(5))
    } else if task.status == TaskStatus::Completed && task.verified_success {
        Ok(ExitCode::SUCCESS)
    } else if task.status == TaskStatus::Completed {
        Ok(ExitCode::from(2))
    } else {
        Ok(ExitCode::from(1))
    }
}

fn parse_file_verify_rule(relative_path: &str, digest: &str) -> Result<VerificationRule, String> {
    let digest = digest.trim();
    if digest.len() != 64 || !digest.chars().all(|ch| ch.is_ascii_hexdigit()) {
        return Err("SHA-256 değeri 64 hex karakter olmalıdır".into());
    }
    if relative_path.trim().is_empty() {
        return Err("doğrulama dosya yolu boş olamaz".into());
    }
    let path = PathBuf::from(relative_path);
    if path.is_absolute() {
        return Err("mutlak dosya yolu reddedildi".into());
    }
    if path
        .components()
        .any(|item| matches!(item, std::path::Component::ParentDir))
    {
        return Err("path traversal reddedildi".into());
    }
    Ok(VerificationRule::FileHash {
        relative_path: relative_path.replace('\\', "/"),
        expected_sha256: digest.to_ascii_lowercase(),
        expected_content: None,
    })
}

fn apply_cli_limits(core: &mut MaratonCore) -> Result<(), String> {
    let mut limits = core.agent_limits();
    if let Some(value) = read_timeout_env("MARATON_TASK_TIMEOUT_MS")? {
        limits.task_timeout_ms = value;
    }
    if let Some(value) = read_timeout_env("MARATON_MODEL_TIMEOUT_MS")? {
        limits.model_timeout_ms = value;
    }
    core.set_agent_limits(limits)
        .map_err(|err| err.to_string())?;
    Ok(())
}

fn read_timeout_env(name: &str) -> Result<Option<u64>, String> {
    let Ok(raw) = env::var(name) else {
        return Ok(None);
    };
    let value = raw
        .trim()
        .parse::<u64>()
        .map_err(|_| format!("{name} pozitif tamsayı olmalıdır"))?;
    if value == 0 {
        return Err(format!("{name} pozitif olmalıdır"));
    }
    Ok(Some(value))
}

fn spawn_signal_cancel(cancellation: CancellationToken) {
    tokio::spawn(async move {
        wait_for_shutdown_signal().await;
        cancellation.cancel();
    });
}

async fn wait_for_shutdown_signal() {
    #[cfg(unix)]
    {
        let mut terminate =
            tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
                .expect("SIGTERM dinleyicisi kurulamadı");
        tokio::select! {
            result = tokio::signal::ctrl_c() => {
                let _ = result;
            }
            _ = terminate.recv() => {}
        }
    }
    #[cfg(not(unix))]
    {
        let _ = tokio::signal::ctrl_c().await;
    }
}

fn is_model_unavailable(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    lower.contains("bağlantı reddedildi")
        || lower.contains("model kullanılamıyor")
        || lower.contains("model bağlantısı yok")
        || lower.contains("modelunavailable")
        || lower.contains("connection refused")
}
