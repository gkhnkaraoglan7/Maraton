use maraton_policy::{load_policy_config, PolicyEngine};
use maraton_tools::{
    classify_termination, enable_tool, install_os_catalog, ExecutionCancel, ExecutionStatus,
    FailingExecutionAuditStore, InvokeRequest, ToolGateway, ToolRegistry,
};
use serde_json::json;
use std::collections::HashSet;
use std::fs;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

fn temp_root(name: &str) -> PathBuf {
    let root = std::env::temp_dir().join(format!(
        "maraton-os-{name}-{}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    fs::create_dir_all(&root).unwrap();
    root
}

fn os_gateway(root: &Path) -> ToolGateway {
    let mut gateway = ToolGateway::new(
        ToolRegistry::new(),
        PolicyEngine::new(load_policy_config(None, None).unwrap()),
    );
    gateway.open_execution_audit(root).unwrap();
    install_os_catalog(&mut gateway, root).unwrap();
    gateway
}

fn observe() -> HashSet<String> {
    HashSet::from(["observe".into()])
}

fn project() -> HashSet<String> {
    HashSet::from(["observe".into(), "project".into()])
}

fn request(
    task_id: &str,
    tool_id: &str,
    call_id: &str,
    args: serde_json::Value,
    perms: HashSet<String>,
) -> InvokeRequest {
    InvokeRequest {
        task_id: task_id.into(),
        call_id: Some(call_id.into()),
        tool_id: tool_id.into(),
        arguments: args,
        granted_permissions: perms,
        approval_id: None,
        requested_risk_level: None,
        raw_model_text: None,
    }
}

fn compile_helper(root: &Path, name: &str, source: &str) -> PathBuf {
    let src = root.join(format!("{name}.c"));
    let bin = root.join(name);
    fs::write(&src, source).unwrap();
    let status = Command::new("cc")
        .args(["-O0", "-o"])
        .arg(&bin)
        .arg(&src)
        .status()
        .unwrap();
    assert!(status.success(), "cc failed for {name}");
    bin
}

fn allow(gateway: &ToolGateway, name: &str, path: PathBuf) {
    gateway.allow_test_executable(name, path).unwrap();
}

#[tokio::test]
async fn safe_readonly_command_runs() {
    let root = temp_root("pwd");
    fs::write(root.join("marker.txt"), "ok").unwrap();
    let mut gateway = os_gateway(&root);
    let result = gateway
        .invoke_call(
            request(
                "task-1",
                "terminal.run",
                "call-1",
                json!({"executable": "pwd"}),
                observe(),
            ),
            &ExecutionCancel::new(),
        )
        .await;
    assert_eq!(result.status, ExecutionStatus::Succeeded);
    assert!(result.execution_performed);
    let output = result.output.unwrap();
    assert_eq!(output["ok"], true);
    assert_eq!(output["exit_code"], 0);
    let stdout = output["stdout"].as_str().unwrap();
    assert!(stdout.contains(root.file_name().unwrap().to_str().unwrap()) || !stdout.is_empty());
    assert!(output.get("verified_success").is_none());
}

#[tokio::test]
async fn unknown_executable_is_rejected() {
    let root = temp_root("unknown-exe");
    let mut gateway = os_gateway(&root);
    let result = gateway
        .invoke_call(
            request(
                "task-1",
                "terminal.run",
                "call-1",
                json!({"executable": "python3", "argv": ["-c", "print(1)"]}),
                observe(),
            ),
            &ExecutionCancel::new(),
        )
        .await;
    assert_eq!(result.status, ExecutionStatus::Failed);
    assert!(!result.execution_performed);
    assert!(result
        .error
        .as_deref()
        .unwrap_or("")
        .contains("executable_not_allowed"));
}

#[tokio::test]
async fn disabled_tool_is_rejected() {
    let root = temp_root("disabled");
    let mut gateway = os_gateway(&root);
    gateway
        .registry_mut()
        .disable_for_tests("terminal.run")
        .unwrap();
    let result = gateway
        .invoke_call(
            request(
                "task-1",
                "terminal.run",
                "call-1",
                json!({"executable": "pwd"}),
                observe(),
            ),
            &ExecutionCancel::new(),
        )
        .await;
    assert_eq!(result.status, ExecutionStatus::Denied);
    assert_eq!(result.reason, "disabled_tool");
    assert!(!result.handler_invoked);
    assert!(!result.execution_performed);
}

#[tokio::test]
async fn invalid_argv_schema_is_rejected() {
    let root = temp_root("schema");
    let mut gateway = os_gateway(&root);
    let result = gateway
        .invoke_call(
            request(
                "task-1",
                "terminal.run",
                "call-1",
                json!({"executable": "ls", "argv": [1, 2]}),
                observe(),
            ),
            &ExecutionCancel::new(),
        )
        .await;
    assert_eq!(result.status, ExecutionStatus::Denied);
    assert!(!result.handler_invoked);
    assert!(result.reason.contains("schema") || result.reason.contains("invalid"));
}

#[tokio::test]
async fn shell_string_injection_is_not_executed() {
    let root = temp_root("inject");
    fs::write(root.join("keep.txt"), "keep").unwrap();
    let mut gateway = os_gateway(&root);
    for executable in ["pwd;id", "bash", "sh", "/bin/pwd", "pwd && id"] {
        let result = gateway
            .invoke_call(
                request(
                    "task-1",
                    "terminal.run",
                    executable,
                    json!({"executable": executable}),
                    observe(),
                ),
                &ExecutionCancel::new(),
            )
            .await;
        assert_ne!(result.status, ExecutionStatus::Succeeded, "{executable}");
        assert!(!result.execution_performed, "{executable}");
    }
    assert!(root.join("keep.txt").exists());
}

#[tokio::test]
async fn working_directory_is_bounded() {
    let root = temp_root("cwd");
    fs::create_dir(root.join("sub")).unwrap();
    let mut gateway = os_gateway(&root);
    let outside = gateway
        .invoke_call(
            request(
                "task-1",
                "terminal.run",
                "call-out",
                json!({"executable": "pwd", "working_directory": "/tmp"}),
                observe(),
            ),
            &ExecutionCancel::new(),
        )
        .await;
    assert_eq!(outside.status, ExecutionStatus::Failed);
    assert!(!outside.execution_performed);

    let traversal = gateway
        .invoke_call(
            request(
                "task-1",
                "terminal.run",
                "call-trav",
                json!({"executable": "pwd", "working_directory": "../"}),
                observe(),
            ),
            &ExecutionCancel::new(),
        )
        .await;
    assert_eq!(traversal.status, ExecutionStatus::Failed);

    let inside = gateway
        .invoke_call(
            request(
                "task-1",
                "terminal.run",
                "call-in",
                json!({"executable": "pwd", "working_directory": "sub"}),
                observe(),
            ),
            &ExecutionCancel::new(),
        )
        .await;
    assert_eq!(inside.status, ExecutionStatus::Succeeded);
    assert!(inside.output.unwrap()["stdout"]
        .as_str()
        .unwrap()
        .contains("sub"));
}

#[tokio::test]
async fn path_traversal_is_blocked() {
    let root = temp_root("trav");
    let mut gateway = os_gateway(&root);
    let cat = gateway
        .invoke_call(
            request(
                "task-1",
                "terminal.run",
                "call-cat",
                json!({"executable": "cat", "argv": ["../../etc/passwd"]}),
                observe(),
            ),
            &ExecutionCancel::new(),
        )
        .await;
    assert_eq!(cat.status, ExecutionStatus::Failed);
    assert!(!cat.execution_performed);

    let read = gateway
        .invoke_call(
            request(
                "task-1",
                "fs.read_file",
                "call-read",
                json!({"path": "../secret"}),
                observe(),
            ),
            &ExecutionCancel::new(),
        )
        .await;
    assert_eq!(read.status, ExecutionStatus::Failed);
}

#[tokio::test]
async fn symlink_escape_is_blocked() {
    let root = temp_root("symlink");
    symlink("/etc/passwd", root.join("escape")).unwrap();
    let mut gateway = os_gateway(&root);
    let read = gateway
        .invoke_call(
            request(
                "task-1",
                "fs.read_file",
                "call-1",
                json!({"path": "escape"}),
                observe(),
            ),
            &ExecutionCancel::new(),
        )
        .await;
    assert_eq!(read.status, ExecutionStatus::Failed);
    assert!(!read.execution_performed);

    let cat = gateway
        .invoke_call(
            request(
                "task-1",
                "terminal.run",
                "call-2",
                json!({"executable": "cat", "argv": ["escape"]}),
                observe(),
            ),
            &ExecutionCancel::new(),
        )
        .await;
    assert_eq!(cat.status, ExecutionStatus::Failed);
}

#[tokio::test]
async fn large_stdout_is_limited() {
    let root = temp_root("stdout-limit");
    let helper = compile_helper(
        &root,
        "maraton-test-stdout",
        r#"
#include <stdio.h>
int main(void) {
    for (int i = 0; i < 20000; i++) putchar('A');
    return 0;
}
"#,
    );
    let mut gateway = os_gateway(&root);
    allow(&gateway, "maraton-test-stdout", helper);
    let result = gateway
        .invoke_call(
            request(
                "task-1",
                "terminal.run",
                "call-1",
                json!({"executable": "maraton-test-stdout", "output_limit": 128}),
                observe(),
            ),
            &ExecutionCancel::new(),
        )
        .await;
    assert_eq!(result.status, ExecutionStatus::Succeeded);
    let output = result.output.unwrap();
    assert_eq!(output["stdout_truncated"], true);
    assert!(output["stdout"].as_str().unwrap().len() <= 128);
}

#[tokio::test]
async fn large_stderr_is_limited() {
    let root = temp_root("stderr-limit");
    let helper = compile_helper(
        &root,
        "maraton-test-stderr",
        r#"
#include <stdio.h>
int main(void) {
    for (int i = 0; i < 20000; i++) fputc('B', stderr);
    return 0;
}
"#,
    );
    let mut gateway = os_gateway(&root);
    allow(&gateway, "maraton-test-stderr", helper);
    let result = gateway
        .invoke_call(
            request(
                "task-1",
                "terminal.run",
                "call-1",
                json!({"executable": "maraton-test-stderr", "output_limit": 128}),
                observe(),
            ),
            &ExecutionCancel::new(),
        )
        .await;
    assert_eq!(result.status, ExecutionStatus::Succeeded);
    let output = result.output.unwrap();
    assert_eq!(output["stderr_truncated"], true);
    assert!(output["stderr"].as_str().unwrap().len() <= 128);
}

#[tokio::test]
async fn command_timeout_is_reported() {
    let root = temp_root("timeout");
    let helper = compile_helper(
        &root,
        "maraton-test-sleep",
        r#"
#include <unistd.h>
int main(void) { sleep(30); return 0; }
"#,
    );
    let mut gateway = os_gateway(&root);
    allow(&gateway, "maraton-test-sleep", helper);
    let result = gateway
        .invoke_call(
            request(
                "task-1",
                "terminal.run",
                "call-1",
                json!({"executable": "maraton-test-sleep", "timeout_ms": 200}),
                observe(),
            ),
            &ExecutionCancel::new(),
        )
        .await;
    assert_eq!(result.status, ExecutionStatus::TimedOut);
    assert!(!result.execution_performed);
}

#[tokio::test]
async fn command_cancellation_is_reported() {
    let root = temp_root("cancel");
    let helper = compile_helper(
        &root,
        "maraton-test-sleep",
        r#"
#include <unistd.h>
int main(void) { sleep(30); return 0; }
"#,
    );
    let mut gateway = os_gateway(&root);
    allow(&gateway, "maraton-test-sleep", helper);
    let cancel = ExecutionCancel::new();
    let cancel_clone = cancel.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(80)).await;
        cancel_clone.cancel();
    });
    let result = gateway
        .invoke_call(
            request(
                "task-1",
                "terminal.run",
                "call-1",
                json!({"executable": "maraton-test-sleep", "timeout_ms": 5000}),
                observe(),
            ),
            &cancel,
        )
        .await;
    assert_eq!(result.status, ExecutionStatus::Cancelled);
    assert!(!result.execution_performed);
}

#[test]
fn unkillable_process_is_reported_uncertain() {
    assert_eq!(classify_termination(true, true, false), "uncertain");
    assert_eq!(classify_termination(true, false, true), "uncertain");
    assert_eq!(classify_termination(false, true, false), "timed_out");
    assert_eq!(classify_termination(false, false, true), "cancelled");
}

#[tokio::test]
async fn child_process_group_is_terminated() {
    let root = temp_root("child");
    let helper = compile_helper(
        &root,
        "maraton-test-fork",
        r#"
#include <stdio.h>
#include <unistd.h>
int main(void) {
    pid_t pid = fork();
    if (pid == 0) { sleep(30); return 0; }
    printf("%d\n", pid);
    fflush(stdout);
    sleep(30);
    return 0;
}
"#,
    );
    let mut gateway = os_gateway(&root);
    allow(&gateway, "maraton-test-fork", helper);
    let result = gateway
        .invoke_call(
            request(
                "task-1",
                "terminal.run",
                "call-1",
                json!({"executable": "maraton-test-fork", "timeout_ms": 300}),
                observe(),
            ),
            &ExecutionCancel::new(),
        )
        .await;
    assert_eq!(result.status, ExecutionStatus::TimedOut);
    tokio::time::sleep(Duration::from_millis(250)).await;
    // Parent times out; leftover child would keep /proc entries. Best-effort check via ps listing.
    let leftover = Command::new("/bin/ps")
        .args(["-eo", "pid,cmd"])
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&leftover.stdout);
    assert!(
        !text.contains(root.join("maraton-test-fork").to_str().unwrap()),
        "child process should not keep running: {text}"
    );
}

#[tokio::test]
async fn exit_code_and_error_category_are_structured() {
    let root = temp_root("exit");
    let helper = compile_helper(
        &root,
        "maraton-test-exit",
        r#"
int main(void) { return 7; }
"#,
    );
    let mut gateway = os_gateway(&root);
    allow(&gateway, "maraton-test-exit", helper);
    let result = gateway
        .invoke_call(
            request(
                "task-1",
                "terminal.run",
                "call-1",
                json!({"executable": "maraton-test-exit"}),
                observe(),
            ),
            &ExecutionCancel::new(),
        )
        .await;
    assert_eq!(result.status, ExecutionStatus::Succeeded);
    let output = result.output.unwrap();
    assert_eq!(output["ok"], false);
    assert_eq!(output["exit_code"], 7);
    assert_eq!(output["error_category"], "nonzero_exit");
    assert_eq!(output["termination"], "exited");
}

#[tokio::test]
async fn application_discovery_finds_known_executable() {
    let root = temp_root("discover");
    let mut gateway = os_gateway(&root);
    let result = gateway
        .invoke_call(
            request(
                "task-1",
                "terminal.discover",
                "call-1",
                json!({"name": "pwd"}),
                observe(),
            ),
            &ExecutionCancel::new(),
        )
        .await;
    assert_eq!(result.status, ExecutionStatus::Succeeded);
    let output = result.output.unwrap();
    assert_eq!(output["found"], true);
    assert!(output["path"].as_str().unwrap().contains("pwd"));

    let apps = gateway
        .invoke_call(
            request(
                "task-1",
                "app.exists",
                "call-2",
                json!({"name": "ls"}),
                observe(),
            ),
            &ExecutionCancel::new(),
        )
        .await;
    assert_eq!(apps.status, ExecutionStatus::Succeeded);
    assert_eq!(apps.output.unwrap()["exists"], true);
}

#[tokio::test]
async fn missing_executable_is_reported() {
    let root = temp_root("missing-exe");
    let mut gateway = os_gateway(&root);
    let discover = gateway
        .invoke_call(
            request(
                "task-1",
                "terminal.discover",
                "call-1",
                json!({"name": "maraton-definitely-missing-bin"}),
                observe(),
            ),
            &ExecutionCancel::new(),
        )
        .await;
    assert_eq!(discover.status, ExecutionStatus::Succeeded);
    let output = discover.output.unwrap();
    assert_eq!(output["found"], false);
    assert_eq!(output["reason"], "executable_not_found");

    let info = gateway
        .invoke_call(
            request(
                "task-1",
                "app.info",
                "call-2",
                json!({"name": "maraton-definitely-missing-bin"}),
                observe(),
            ),
            &ExecutionCancel::new(),
        )
        .await;
    assert_eq!(info.status, ExecutionStatus::Succeeded);
    let info_out = info.output.unwrap();
    assert_eq!(info_out["found"], false);
    assert_eq!(info_out["reason"], "application_not_found");
}

#[tokio::test]
async fn project_file_can_be_read() {
    let root = temp_root("read");
    fs::write(root.join("notes.txt"), "merhaba maraton").unwrap();
    let mut gateway = os_gateway(&root);
    let result = gateway
        .invoke_call(
            request(
                "task-1",
                "fs.read_file",
                "call-1",
                json!({"path": "notes.txt"}),
                observe(),
            ),
            &ExecutionCancel::new(),
        )
        .await;
    assert_eq!(result.status, ExecutionStatus::Succeeded);
    assert_eq!(result.output.unwrap()["content"], "merhaba maraton");
}

#[tokio::test]
async fn write_preview_produces_diff_without_changing_file() {
    let root = temp_root("preview");
    fs::write(root.join("notes.txt"), "eski").unwrap();
    let mut gateway = os_gateway(&root);
    enable_tool(&mut gateway, "fs.write_file").unwrap();
    let result = gateway
        .invoke_call(
            request(
                "task-1",
                "fs.write_file",
                "call-1",
                json!({"path": "notes.txt", "content": "yeni", "preview": true}),
                project(),
            ),
            &ExecutionCancel::new(),
        )
        .await;
    assert_eq!(result.status, ExecutionStatus::Succeeded);
    let output = result.output.unwrap();
    assert_eq!(output["preview"], true);
    assert!(output["diff"].as_str().unwrap().contains("eski"));
    assert_eq!(fs::read_to_string(root.join("notes.txt")).unwrap(), "eski");
}

#[tokio::test]
async fn write_file_is_audited() {
    let root = temp_root("write-audit");
    let mut gateway = os_gateway(&root);
    enable_tool(&mut gateway, "fs.write_file").unwrap();
    let result = gateway
        .invoke_call(
            request(
                "task-1",
                "fs.write_file",
                "call-1",
                json!({"path": "out.txt", "content": "yazildi"}),
                project(),
            ),
            &ExecutionCancel::new(),
        )
        .await;
    assert_eq!(result.status, ExecutionStatus::Succeeded);
    assert_eq!(fs::read_to_string(root.join("out.txt")).unwrap(), "yazildi");
    let records = gateway.execution_audit_records().unwrap();
    assert!(records.iter().any(|item| item.tool_id == "fs.write_file"
        && item.execution_performed
        && item.execution_status == "succeeded"));
}

#[tokio::test]
async fn delete_is_disabled_by_default() {
    let root = temp_root("delete");
    fs::write(root.join("gone.txt"), "x").unwrap();
    let mut gateway = os_gateway(&root);
    assert!(!gateway.registry().get("fs.delete_file").unwrap().enabled);
    let result = gateway
        .invoke_call(
            request(
                "task-1",
                "fs.delete_file",
                "call-1",
                json!({"path": "gone.txt"}),
                project(),
            ),
            &ExecutionCancel::new(),
        )
        .await;
    assert_eq!(result.status, ExecutionStatus::Denied);
    assert!(!result.handler_invoked);
    assert!(root.join("gone.txt").exists());
}

#[tokio::test]
async fn policy_deny_does_not_run_handler() {
    let root = temp_root("policy-deny");
    let mut gateway = os_gateway(&root);
    gateway
        .registry_mut()
        .disable_for_tests("fs.read_file")
        .unwrap();
    let result = gateway
        .invoke_call(
            request(
                "task-1",
                "fs.read_file",
                "call-1",
                json!({"path": "notes.txt"}),
                observe(),
            ),
            &ExecutionCancel::new(),
        )
        .await;
    assert_eq!(result.status, ExecutionStatus::Denied);
    assert_eq!(result.reason, "disabled_tool");
    assert!(!result.handler_invoked);
}

#[tokio::test]
async fn audit_write_failure_does_not_report_success() {
    let root = temp_root("audit-fail");
    let mut gateway = os_gateway(&root);
    gateway.set_execution_audit(Box::new(FailingExecutionAuditStore));
    let result = gateway
        .invoke_call(
            request(
                "task-1",
                "terminal.run",
                "call-1",
                json!({"executable": "pwd"}),
                observe(),
            ),
            &ExecutionCancel::new(),
        )
        .await;
    assert_eq!(result.status, ExecutionStatus::AuditFailed);
    assert!(!result.execution_performed);
}

#[tokio::test]
async fn idempotent_replay_does_not_double_execute() {
    let root = temp_root("idem");
    let mut gateway = os_gateway(&root);
    let first = gateway
        .invoke_call(
            request(
                "task-1",
                "terminal.run",
                "call-1",
                json!({"executable": "pwd"}),
                observe(),
            ),
            &ExecutionCancel::new(),
        )
        .await;
    assert_eq!(first.status, ExecutionStatus::Succeeded);
    let second = gateway
        .invoke_call(
            request(
                "task-1",
                "terminal.run",
                "call-2",
                json!({"executable": "pwd"}),
                observe(),
            ),
            &ExecutionCancel::new(),
        )
        .await;
    assert_eq!(second.status, ExecutionStatus::Succeeded);
    assert_eq!(second.idempotency_result, "replayed");
    assert!(!second.handler_invoked);
    assert_eq!(second.output, first.output);
}

#[tokio::test]
async fn execution_result_does_not_produce_verified_success() {
    let root = temp_root("verify");
    let mut gateway = os_gateway(&root);
    let result = gateway
        .invoke_call(
            request(
                "task-1",
                "terminal.run",
                "call-1",
                json!({"executable": "uname"}),
                observe(),
            ),
            &ExecutionCancel::new(),
        )
        .await;
    assert_eq!(result.status, ExecutionStatus::Succeeded);
    let encoded = serde_json::to_value(&result).unwrap();
    assert!(encoded.get("verified_success").is_none());
    assert!(!result.tool_message().contains("verified_success"));
}
