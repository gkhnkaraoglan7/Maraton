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

async fn preview_then_mutate(
    gateway: &mut ToolGateway,
    task_id: &str,
    tool_id: &str,
    call_id: &str,
    args: serde_json::Value,
    perms: HashSet<String>,
) -> maraton_tools::ExecutionResult {
    let mut preview_args = args.clone();
    preview_args
        .as_object_mut()
        .expect("preview args object")
        .insert("preview".into(), json!(true));
    let preview = gateway
        .invoke_call(
            request(
                task_id,
                tool_id,
                &format!("{call_id}-preview"),
                preview_args,
                perms.clone(),
            ),
            &ExecutionCancel::new(),
        )
        .await;
    if preview.status != ExecutionStatus::Succeeded {
        return preview;
    }
    gateway
        .invoke_call(
            request(task_id, tool_id, call_id, args, perms),
            &ExecutionCancel::new(),
        )
        .await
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
        .registry_mut_for_tests()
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
async fn read_after_write_returns_fresh_file_content() {
    let root = temp_root("read-after-write");
    fs::write(root.join("editme.txt"), "eski-deger\n").unwrap();
    let mut gateway = os_gateway(&root);
    enable_tool(&mut gateway, "fs.write_file").unwrap();
    let first = gateway
        .invoke_call(
            request(
                "task-edit",
                "fs.read_file",
                "call-read-1",
                json!({"path": "editme.txt"}),
                observe(),
            ),
            &ExecutionCancel::new(),
        )
        .await;
    assert_eq!(first.status, ExecutionStatus::Succeeded);
    assert_eq!(first.output.as_ref().unwrap()["content"], "eski-deger\n");
    let written = preview_then_mutate(
        &mut gateway,
        "task-edit",
        "fs.write_file",
        "call-write-1",
        json!({"path": "editme.txt", "content": "yeni-deger\n", "preview": false}),
        project(),
    )
    .await;
    assert_eq!(written.status, ExecutionStatus::Succeeded);
    assert_eq!(
        fs::read_to_string(root.join("editme.txt")).unwrap(),
        "yeni-deger\n"
    );
    let second = gateway
        .invoke_call(
            request(
                "task-edit",
                "fs.read_file",
                "call-read-2",
                json!({"path": "editme.txt"}),
                observe(),
            ),
            &ExecutionCancel::new(),
        )
        .await;
    assert_eq!(second.status, ExecutionStatus::Succeeded);
    assert!(
        second.handler_invoked,
        "yazmadan sonraki okuma eski sonucu tekrarlamamalı: {}",
        second.reason
    );
    assert_eq!(second.reason, "executed");
    assert_eq!(second.output.as_ref().unwrap()["content"], "yeni-deger\n");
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
    assert_eq!(output["path"], "notes.txt");
    assert_eq!(output["reuse_arguments"]["path"], "notes.txt");
    assert_eq!(output["reuse_arguments"]["content"], "yeni");
    assert!(output["diff"].as_str().unwrap().contains("eski"));
    assert_eq!(fs::read_to_string(root.join("notes.txt")).unwrap(), "eski");
}

#[tokio::test]
async fn write_without_preview_is_denied() {
    let root = temp_root("write-no-preview");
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
    assert_eq!(result.status, ExecutionStatus::Denied);
    assert_eq!(result.reason, "preview_required");
    assert!(!result.handler_invoked);
    assert!(!root.join("out.txt").exists());
}

#[tokio::test]
async fn write_file_is_audited() {
    let root = temp_root("write-audit");
    let mut gateway = os_gateway(&root);
    enable_tool(&mut gateway, "fs.write_file").unwrap();
    let preview = gateway
        .invoke_call(
            request(
                "task-1",
                "fs.write_file",
                "call-preview",
                json!({"path": "out.txt", "content": "yazildi", "preview": true}),
                project(),
            ),
            &ExecutionCancel::new(),
        )
        .await;
    assert_eq!(preview.status, ExecutionStatus::Succeeded);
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
        .registry_mut_for_tests()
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

#[tokio::test]
async fn project_write_inside_root_succeeds() {
    let root = temp_root("write-ok");
    let mut gateway = os_gateway(&root);
    enable_tool(&mut gateway, "fs.write_file").unwrap();
    let preview = gateway
        .invoke_call(
            request(
                "task-1",
                "fs.write_file",
                "call-preview",
                json!({"path": "nested/out.txt", "content": "icerik", "preview": true}),
                project(),
            ),
            &ExecutionCancel::new(),
        )
        .await;
    assert_eq!(preview.status, ExecutionStatus::Succeeded);
    let result = gateway
        .invoke_call(
            request(
                "task-1",
                "fs.write_file",
                "call-1",
                json!({"path": "nested/out.txt", "content": "icerik"}),
                project(),
            ),
            &ExecutionCancel::new(),
        )
        .await;
    assert_eq!(result.status, ExecutionStatus::Succeeded);
    assert_eq!(
        fs::read_to_string(root.join("nested/out.txt")).unwrap(),
        "icerik"
    );
}

#[tokio::test]
async fn nested_symlink_escape_is_rejected_by_read() {
    let root = temp_root("nested-link");
    let outside = temp_root("nested-out");
    fs::write(outside.join("secret.txt"), "gizli").unwrap();
    fs::create_dir(root.join("inner")).unwrap();
    symlink(&outside, root.join("inner/link")).unwrap();
    symlink(root.join("inner/link"), root.join("chain")).unwrap();
    let mut gateway = os_gateway(&root);
    let result = gateway
        .invoke_call(
            request(
                "task-1",
                "fs.read_file",
                "call-1",
                json!({"path": "chain/secret.txt"}),
                observe(),
            ),
            &ExecutionCancel::new(),
        )
        .await;
    assert_eq!(result.status, ExecutionStatus::Failed);
    assert!(!result.execution_performed);
}

#[tokio::test]
async fn symlink_swap_race_cannot_write_outside() {
    let root = temp_root("race-link");
    let outside = temp_root("race-out");
    fs::write(outside.join("secret.txt"), "dokunma").unwrap();
    fs::write(root.join("notes.txt"), "icerde").unwrap();
    let mut gateway = os_gateway(&root);
    enable_tool(&mut gateway, "fs.write_file").unwrap();
    let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let flag = std::sync::Arc::clone(&stop);
    let root_clone = root.clone();
    let outside_clone = outside.clone();
    let attacker = std::thread::spawn(move || {
        while !flag.load(std::sync::atomic::Ordering::SeqCst) {
            let _ = fs::remove_file(root_clone.join("notes.txt"));
            let _ = symlink(
                outside_clone.join("secret.txt"),
                root_clone.join("notes.txt"),
            );
            let _ = fs::remove_file(root_clone.join("notes.txt"));
            let _ = fs::write(root_clone.join("notes.txt"), "icerde");
        }
    });
    for index in 0..40 {
        let _ = gateway
            .invoke_call(
                request(
                    "task-1",
                    "fs.write_file",
                    &format!("call-{index}"),
                    json!({"path": "notes.txt", "content": "pwned"}),
                    project(),
                ),
                &ExecutionCancel::new(),
            )
            .await;
        assert_eq!(
            fs::read_to_string(outside.join("secret.txt")).unwrap(),
            "dokunma"
        );
    }
    stop.store(true, std::sync::atomic::Ordering::SeqCst);
    attacker.join().unwrap();
    assert_eq!(
        fs::read_to_string(outside.join("secret.txt")).unwrap(),
        "dokunma"
    );
}

#[tokio::test]
async fn directory_swap_race_cannot_write_outside() {
    let root = temp_root("race-dir");
    let outside = temp_root("race-dir-out");
    fs::create_dir(root.join("work")).unwrap();
    fs::write(outside.join("out.txt"), "dokunma").unwrap();
    let mut gateway = os_gateway(&root);
    enable_tool(&mut gateway, "fs.write_file").unwrap();
    let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let flag = std::sync::Arc::clone(&stop);
    let root_clone = root.clone();
    let outside_clone = outside.clone();
    let attacker = std::thread::spawn(move || {
        while !flag.load(std::sync::atomic::Ordering::SeqCst) {
            let _ = fs::rename(root_clone.join("work"), root_clone.join("work.bak"));
            let _ = symlink(&outside_clone, root_clone.join("work"));
            let _ = fs::remove_file(root_clone.join("work"));
            let _ = fs::rename(root_clone.join("work.bak"), root_clone.join("work"));
        }
    });
    for index in 0..40 {
        let _ = gateway
            .invoke_call(
                request(
                    "task-1",
                    "fs.write_file",
                    &format!("call-{index}"),
                    json!({"path": "work/out.txt", "content": "pwned"}),
                    project(),
                ),
                &ExecutionCancel::new(),
            )
            .await;
        assert_eq!(
            fs::read_to_string(outside.join("out.txt")).unwrap(),
            "dokunma"
        );
    }
    stop.store(true, std::sync::atomic::Ordering::SeqCst);
    attacker.join().unwrap();
    assert_eq!(
        fs::read_to_string(outside.join("out.txt")).unwrap(),
        "dokunma"
    );
}

#[tokio::test]
async fn copy_and_move_cannot_follow_outside_symlink() {
    let root = temp_root("copy-move");
    let outside = temp_root("copy-move-out");
    fs::write(root.join("src.txt"), "kaynak").unwrap();
    fs::write(outside.join("dest.txt"), "dokunma").unwrap();
    symlink(outside.join("dest.txt"), root.join("dest-link")).unwrap();
    let mut gateway = os_gateway(&root);
    enable_tool(&mut gateway, "fs.copy_file").unwrap();
    enable_tool(&mut gateway, "fs.move_file").unwrap();
    let copy = preview_then_mutate(
        &mut gateway,
        "task-1",
        "fs.copy_file",
        "call-copy",
        json!({"path": "src.txt", "to": "dest-link"}),
        project(),
    )
    .await;
    assert_eq!(copy.status, ExecutionStatus::Failed);
    assert_eq!(
        fs::read_to_string(outside.join("dest.txt")).unwrap(),
        "dokunma"
    );
    let moved = preview_then_mutate(
        &mut gateway,
        "task-1",
        "fs.move_file",
        "call-move",
        json!({"path": "src.txt", "to": "dest-link"}),
        project(),
    )
    .await;
    assert_eq!(moved.status, ExecutionStatus::Failed);
    assert_eq!(
        fs::read_to_string(outside.join("dest.txt")).unwrap(),
        "dokunma"
    );
    assert!(root.join("src.txt").exists());
}

#[tokio::test]
async fn normal_list_metadata_and_search_still_work() {
    let root = temp_root("normal-fs");
    fs::write(root.join("notes.txt"), "ara-beni").unwrap();
    let mut gateway = os_gateway(&root);
    let list = gateway
        .invoke_call(
            request(
                "task-1",
                "fs.list_directory",
                "call-list",
                json!({"path": "."}),
                observe(),
            ),
            &ExecutionCancel::new(),
        )
        .await;
    assert_eq!(list.status, ExecutionStatus::Succeeded);
    let meta = gateway
        .invoke_call(
            request(
                "task-1",
                "fs.file_metadata",
                "call-meta",
                json!({"path": "notes.txt"}),
                observe(),
            ),
            &ExecutionCancel::new(),
        )
        .await;
    assert_eq!(meta.status, ExecutionStatus::Succeeded);
    let search = gateway
        .invoke_call(
            request(
                "task-1",
                "fs.search_files",
                "call-search",
                json!({"query": "notes"}),
                observe(),
            ),
            &ExecutionCancel::new(),
        )
        .await;
    assert_eq!(search.status, ExecutionStatus::Succeeded);
    assert!(!search.output.unwrap()["hits"]
        .as_array()
        .unwrap()
        .is_empty());
}

#[tokio::test]
async fn delete_policy_and_disabled_write_defaults_are_unchanged() {
    let root = temp_root("policy-same");
    fs::write(root.join("gone.txt"), "x").unwrap();
    let mut gateway = os_gateway(&root);
    assert!(!gateway.registry().get("fs.delete_file").unwrap().enabled);
    assert!(!gateway.registry().get("fs.write_file").unwrap().enabled);
    let delete = gateway
        .invoke_call(
            request(
                "task-1",
                "fs.delete_file",
                "call-del",
                json!({"path": "gone.txt"}),
                project(),
            ),
            &ExecutionCancel::new(),
        )
        .await;
    assert_eq!(delete.status, ExecutionStatus::Denied);
    assert!(!delete.handler_invoked);
    let write = gateway
        .invoke_call(
            request(
                "task-1",
                "fs.write_file",
                "call-write",
                json!({"path": "gone.txt", "content": "y"}),
                project(),
            ),
            &ExecutionCancel::new(),
        )
        .await;
    assert_eq!(write.status, ExecutionStatus::Denied);
    assert_eq!(fs::read_to_string(root.join("gone.txt")).unwrap(), "x");
}

#[tokio::test]
async fn hardlinked_file_is_rejected_by_read_file() {
    let root = temp_root("hard-read");
    let outside = temp_root("hard-read-out");
    fs::write(outside.join("secret.txt"), "gizli-hardlink").unwrap();
    fs::hard_link(outside.join("secret.txt"), root.join("alias.txt")).unwrap();
    let mut gateway = os_gateway(&root);
    let result = gateway
        .invoke_call(
            request(
                "task-1",
                "fs.read_file",
                "call-1",
                json!({"path": "alias.txt"}),
                observe(),
            ),
            &ExecutionCancel::new(),
        )
        .await;
    assert_eq!(result.status, ExecutionStatus::Failed);
    assert!(!result.execution_performed);
    assert_eq!(
        fs::read_to_string(outside.join("secret.txt")).unwrap(),
        "gizli-hardlink"
    );
}

#[tokio::test]
async fn hardlinked_file_is_rejected_as_copy_source() {
    let root = temp_root("hard-copy");
    let outside = temp_root("hard-copy-out");
    fs::write(outside.join("secret.txt"), "gizli-kopya").unwrap();
    fs::hard_link(outside.join("secret.txt"), root.join("alias.txt")).unwrap();
    let mut gateway = os_gateway(&root);
    enable_tool(&mut gateway, "fs.copy_file").unwrap();
    let result = preview_then_mutate(
        &mut gateway,
        "task-1",
        "fs.copy_file",
        "call-1",
        json!({"path": "alias.txt", "to": "copied.txt"}),
        project(),
    )
    .await;
    assert_eq!(result.status, ExecutionStatus::Failed);
    assert!(!root.join("copied.txt").exists());
    assert_eq!(
        fs::read_to_string(outside.join("secret.txt")).unwrap(),
        "gizli-kopya"
    );
}

#[tokio::test]
async fn hardlink_metadata_reports_nlink_without_reading_target() {
    let root = temp_root("hard-meta");
    let outside = temp_root("hard-meta-out");
    fs::write(outside.join("secret.txt"), "meta-gizli").unwrap();
    fs::hard_link(outside.join("secret.txt"), root.join("alias.txt")).unwrap();
    let mut gateway = os_gateway(&root);
    let result = gateway
        .invoke_call(
            request(
                "task-1",
                "fs.file_metadata",
                "call-1",
                json!({"path": "alias.txt"}),
                observe(),
            ),
            &ExecutionCancel::new(),
        )
        .await;
    assert_eq!(result.status, ExecutionStatus::Succeeded);
    let output = result.output.unwrap();
    assert!(output["nlink"].as_u64().unwrap() > 1);
    assert_eq!(output["hardlink_risk"], true);
    assert_eq!(
        fs::read_to_string(outside.join("secret.txt")).unwrap(),
        "meta-gizli"
    );
}

#[tokio::test]
async fn normal_single_link_file_read_still_works() {
    let root = temp_root("single-read");
    fs::write(root.join("notes.txt"), "tek-link").unwrap();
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
    assert_eq!(result.output.unwrap()["content"], "tek-link");
}

#[tokio::test]
async fn preview_cannot_be_reused_after_argument_change() {
    let root = temp_root("preview-rebind");
    let mut gateway = os_gateway(&root);
    enable_tool(&mut gateway, "fs.write_file").unwrap();
    let preview = gateway
        .invoke_call(
            request(
                "task-1",
                "fs.write_file",
                "call-preview",
                json!({"path": "out.txt", "content": "bir", "preview": true}),
                project(),
            ),
            &ExecutionCancel::new(),
        )
        .await;
    assert_eq!(preview.status, ExecutionStatus::Succeeded);
    let changed = gateway
        .invoke_call(
            request(
                "task-1",
                "fs.write_file",
                "call-write",
                json!({"path": "out.txt", "content": "iki"}),
                project(),
            ),
            &ExecutionCancel::new(),
        )
        .await;
    assert_eq!(changed.status, ExecutionStatus::Denied);
    assert_eq!(changed.reason, "preview_required");
    assert!(!root.join("out.txt").exists());
}

#[tokio::test]
async fn preview_receipt_is_single_use() {
    let root = temp_root("preview-once");
    let mut gateway = os_gateway(&root);
    enable_tool(&mut gateway, "fs.write_file").unwrap();
    let preview = gateway
        .invoke_call(
            request(
                "task-1",
                "fs.write_file",
                "call-preview",
                json!({"path": "out.txt", "content": "bir", "preview": true}),
                project(),
            ),
            &ExecutionCancel::new(),
        )
        .await;
    assert_eq!(preview.status, ExecutionStatus::Succeeded);
    let first = gateway
        .invoke_call(
            request(
                "task-1",
                "fs.write_file",
                "call-write-1",
                json!({"path": "out.txt", "content": "bir"}),
                project(),
            ),
            &ExecutionCancel::new(),
        )
        .await;
    assert_eq!(first.status, ExecutionStatus::Succeeded);
    let replay = gateway
        .invoke_call(
            request(
                "task-1",
                "fs.write_file",
                "call-write-2",
                json!({"path": "out.txt", "content": "bir"}),
                project(),
            ),
            &ExecutionCancel::new(),
        )
        .await;
    assert_eq!(replay.status, ExecutionStatus::Denied);
    assert_eq!(replay.reason, "preview_required");
    assert!(!replay.handler_invoked);
}

#[tokio::test]
async fn copy_without_preview_is_denied() {
    let root = temp_root("copy-no-preview");
    fs::write(root.join("src.txt"), "kaynak").unwrap();
    let mut gateway = os_gateway(&root);
    enable_tool(&mut gateway, "fs.copy_file").unwrap();
    let denied = gateway
        .invoke_call(
            request(
                "task-1",
                "fs.copy_file",
                "call-copy",
                json!({"path": "src.txt", "to": "dst.txt"}),
                project(),
            ),
            &ExecutionCancel::new(),
        )
        .await;
    assert_eq!(denied.status, ExecutionStatus::Denied);
    assert_eq!(denied.reason, "preview_required");
    assert!(!denied.handler_invoked);
    assert!(!root.join("dst.txt").exists());
}

#[tokio::test]
async fn find_dot_argv_keeps_gnu_path_before_expression() {
    let root = temp_root("find-dot");
    fs::write(root.join("marker.txt"), "ok").unwrap();
    let mut gateway = os_gateway(&root);
    let result = gateway
        .invoke_call(
            request(
                "task-find",
                "terminal.run",
                "call-find",
                json!({"executable": "find", "argv": ["."], "timeout_ms": 2000}),
                observe(),
            ),
            &ExecutionCancel::new(),
        )
        .await;
    assert_eq!(result.status, ExecutionStatus::Succeeded, "{result:?}");
    let output = result.output.expect("find output");
    let argv = output["argv"].as_array().expect("argv");
    let argv_text: Vec<&str> = argv.iter().filter_map(|item| item.as_str()).collect();
    let path_at = argv_text
        .iter()
        .position(|item| !item.starts_with('-'))
        .expect("find yolu");
    if let Some(maxdepth_at) = argv_text.iter().position(|item| *item == "-maxdepth") {
        assert!(
            path_at < maxdepth_at,
            "find yolu -maxdepth ifadesinden önce olmalı: {argv_text:?}"
        );
    }
    let stdout = output["stdout"].as_str().unwrap_or("");
    assert!(
        stdout.contains("marker.txt"),
        "find . proje dosyasını bulmalı: {stdout}"
    );
}

#[tokio::test]
async fn command_timeout_ms_one_cannot_succeed_after_budget() {
    let root = temp_root("timeout-one");
    for index in 0..400 {
        fs::write(root.join(format!("n{index}.txt")), "x".repeat(200)).unwrap();
    }
    let mut gateway = os_gateway(&root);
    let result = gateway
        .invoke_call(
            request(
                "task-timeout-one",
                "terminal.run",
                "call-timeout-one",
                json!({"executable": "find", "argv": ["."], "timeout_ms": 1}),
                observe(),
            ),
            &ExecutionCancel::new(),
        )
        .await;
    let duration_ms = result
        .output
        .as_ref()
        .and_then(|value| value.get("duration_ms"))
        .and_then(|value| value.as_u64())
        .unwrap_or(u64::MAX);
    let timed_out = result.status == ExecutionStatus::TimedOut
        || result
            .output
            .as_ref()
            .and_then(|value| value.get("timed_out"))
            .and_then(|value| value.as_bool())
            == Some(true);
    assert!(
        timed_out || duration_ms <= 1,
        "timeout_ms=1 aşıldıysa timed_out olmalı: status={:?} duration_ms={duration_ms} output={:?}",
        result.status,
        result.output
    );
}

#[tokio::test]
async fn command_timeout_budget_includes_elapsed_runtime() {
    let root = temp_root("timeout-budget");
    for index in 0..400 {
        fs::write(root.join(format!("n{index}.txt")), "x".repeat(200)).unwrap();
    }
    let mut gateway = os_gateway(&root);
    for attempt in 0..12 {
        let result = gateway
            .invoke_call(
                request(
                    "task-timeout-budget",
                    "terminal.run",
                    &format!("call-timeout-budget-{attempt}"),
                    json!({"executable": "find", "argv": ["."], "timeout_ms": 1}),
                    observe(),
                ),
                &ExecutionCancel::new(),
            )
            .await;
        let duration_ms = result
            .output
            .as_ref()
            .and_then(|value| value.get("duration_ms"))
            .and_then(|value| value.as_u64())
            .unwrap_or(0);
        let timed_out = result.status == ExecutionStatus::TimedOut
            || result
                .output
                .as_ref()
                .and_then(|value| value.get("timed_out"))
                .and_then(|value| value.as_bool())
                == Some(true);
        assert!(
            timed_out || duration_ms <= 1,
            "deneme {attempt}: timeout_ms=1 aşıldı ama timed_out yok: status={:?} duration_ms={duration_ms}",
            result.status
        );
        if timed_out {
            return;
        }
    }
}

#[tokio::test]
async fn file_observation_reports_sha256_and_trailing_newline() {
    let root = temp_root("file-evidence");
    fs::write(root.join("live10.txt"), b"MARATON-LIVE-FILE-10").unwrap();
    let mut gateway = os_gateway(&root);
    enable_tool(&mut gateway, "fs.write_file").unwrap();
    let without_nl = Command::new("sha256sum")
        .arg(root.join("live10.txt"))
        .output()
        .unwrap();
    let without_nl = String::from_utf8_lossy(&without_nl.stdout)
        .split_whitespace()
        .next()
        .unwrap()
        .to_string();
    let read = gateway
        .invoke_call(
            request(
                "task-1",
                "fs.read_file",
                "call-read",
                json!({"path": "live10.txt"}),
                observe(),
            ),
            &ExecutionCancel::new(),
        )
        .await;
    assert_eq!(read.status, ExecutionStatus::Succeeded);
    let read_out = read.output.unwrap();
    assert_eq!(read_out["size"], 20);
    assert_eq!(read_out["sha256"], without_nl);
    assert_eq!(read_out["ends_with_newline"], false);
    let meta = gateway
        .invoke_call(
            request(
                "task-1",
                "fs.file_metadata",
                "call-meta",
                json!({"path": "live10.txt"}),
                observe(),
            ),
            &ExecutionCancel::new(),
        )
        .await;
    assert_eq!(meta.status, ExecutionStatus::Succeeded);
    let meta_out = meta.output.unwrap();
    assert_eq!(meta_out["sha256"], without_nl);
    assert_eq!(meta_out["ends_with_newline"], false);
    let preview = gateway
        .invoke_call(
            request(
                "task-1",
                "fs.write_file",
                "call-preview",
                json!({"path": "live10.txt", "content": "MARATON-LIVE-FILE-10\n", "preview": true}),
                project(),
            ),
            &ExecutionCancel::new(),
        )
        .await;
    assert_eq!(preview.status, ExecutionStatus::Succeeded);
    let preview_out = preview.output.unwrap();
    assert_eq!(preview_out["bytes"], 21);
    assert_eq!(preview_out["ends_with_newline"], true);
    assert_ne!(preview_out["sha256"], without_nl);
    let write = gateway
        .invoke_call(
            request(
                "task-1",
                "fs.write_file",
                "call-write",
                json!({"path": "live10.txt", "content": "MARATON-LIVE-FILE-10\n", "preview": false}),
                project(),
            ),
            &ExecutionCancel::new(),
        )
        .await;
    assert_eq!(write.status, ExecutionStatus::Succeeded);
    let write_out = write.output.unwrap();
    assert_eq!(write_out["bytes"], 21);
    assert_eq!(write_out["ends_with_newline"], true);
    assert_eq!(
        fs::read(root.join("live10.txt")).unwrap(),
        b"MARATON-LIVE-FILE-10\n"
    );
    assert_eq!(write_out["sha256"], preview_out["sha256"]);
}

#[tokio::test]
async fn identical_write_preview_replays_instead_of_blocking() {
    let root = temp_root("preview-replay");
    let mut gateway = os_gateway(&root);
    enable_tool(&mut gateway, "fs.write_file").unwrap();
    let args = json!({"path": "live10.txt", "content": "MARATON-LIVE-FILE-10\n", "preview": true});
    let first = gateway
        .invoke_call(
            request(
                "task-1",
                "fs.write_file",
                "call-preview-1",
                args.clone(),
                project(),
            ),
            &ExecutionCancel::new(),
        )
        .await;
    assert_eq!(first.status, ExecutionStatus::Succeeded);
    assert_eq!(first.output.as_ref().unwrap()["utf8_chars"], 21);
    let second = gateway
        .invoke_call(
            request("task-1", "fs.write_file", "call-preview-2", args, project()),
            &ExecutionCancel::new(),
        )
        .await;
    assert_eq!(second.status, ExecutionStatus::Succeeded);
    assert_eq!(second.idempotency_result, "replayed");
    assert!(!second.handler_invoked);
    assert!(!root.join("live10.txt").exists());
    let write = gateway
        .invoke_call(
            request(
                "task-1",
                "fs.write_file",
                "call-write",
                json!({"path": "live10.txt", "content": "MARATON-LIVE-FILE-10\n", "preview": false}),
                project(),
            ),
            &ExecutionCancel::new(),
        )
        .await;
    assert_eq!(write.status, ExecutionStatus::Succeeded);
    assert_eq!(
        fs::read(root.join("live10.txt")).unwrap(),
        b"MARATON-LIVE-FILE-10\n"
    );
}

#[test]
fn write_file_description_requires_real_newline_not_backslash_n_text() {
    let root = temp_root("write-desc");
    let gateway = os_gateway(&root);
    let description = gateway
        .registry()
        .get("fs.write_file")
        .unwrap()
        .description
        .clone();
    assert!(description.contains("gerçek satır sonu"));
    assert!(!description.contains("JSON arguments içinde satır sonu kaçışlanır"));
    let config_preview = gateway
        .registry()
        .get("config.preview")
        .unwrap()
        .description
        .clone();
    assert!(config_preview.contains("MARATON yapılandırma"));
    assert!(config_preview.contains("fs.write_file"));
    let schema = gateway
        .registry()
        .get("config.preview")
        .unwrap()
        .input_schema
        .clone();
    assert!(schema["properties"].get("path").is_none());
    assert_eq!(schema["properties"]["name"]["type"], "string");
    assert!(!gateway.registry().get("config.preview").unwrap().enabled);
    assert!(!gateway.registry().get("package.preview").unwrap().enabled);
    let write_schema = gateway
        .registry()
        .get("fs.write_file")
        .unwrap()
        .input_schema
        .clone();
    let content_description = write_schema["properties"]["content"]["description"]
        .as_str()
        .unwrap_or("");
    assert!(content_description.contains("gerçek satır sonu"));
    assert!(!content_description.contains("\\n"));
}

#[tokio::test]
async fn process_list_output_fits_tool_context_budget() {
    let root = temp_root("process-list-budget");
    let mut gateway = os_gateway(&root);
    let result = gateway
        .invoke_call(
            request("task-1", "process.list", "call-1", json!({}), observe()),
            &ExecutionCancel::new(),
        )
        .await;
    assert_eq!(result.status, ExecutionStatus::Succeeded);
    let output = result.output.expect("process.list çıktısı");
    let processes = output["processes"].as_array().expect("processes dizisi");
    assert!(!processes.is_empty(), "süreç listesi boş olmamalı");
    let blob = serde_json::to_string(&output).unwrap();
    assert!(
        blob.chars().count() <= 4200,
        "process.list çıktısı araç bağlam bütçesini aşıyor: {}",
        blob.chars().count()
    );
}

#[tokio::test]
async fn write_stays_disabled_without_session_grant() {
    let root = temp_root("write-closed");
    let mut gateway = os_gateway(&root);
    let result = gateway
        .invoke_call(
            request(
                "task-1",
                "fs.write_file",
                "call-1",
                json!({"path": "out.txt", "content": "x", "preview": true}),
                project(),
            ),
            &ExecutionCancel::new(),
        )
        .await;
    assert_eq!(result.status, ExecutionStatus::Denied);
    assert!(!result.handler_invoked);
}

#[tokio::test]
async fn missing_read_reports_nearby_file_names() {
    let root = temp_root("nearby-read");
    fs::write(root.join("NOTE.txt"), b"MARATON-INTEGRATION-23\n").unwrap();
    let mut gateway = os_gateway(&root);
    let read = gateway
        .invoke_call(
            request(
                "task-1",
                "fs.read_file",
                "call-missing",
                json!({"path": "NOT.txt"}),
                observe(),
            ),
            &ExecutionCancel::new(),
        )
        .await;
    assert_eq!(read.status, ExecutionStatus::Failed);
    assert!(read.handler_invoked);
    assert!(!read.execution_performed);
    let error = read.error.unwrap_or_default();
    assert!(
        error.contains("path_not_found"),
        "eksik dosya path_not_found kalmalı: {error}"
    );
    assert!(
        error.contains("NOTE.txt"),
        "yakın dosya adı hata kanıtında olmalı: {error}"
    );
    assert_eq!(
        fs::read(root.join("NOTE.txt")).unwrap(),
        b"MARATON-INTEGRATION-23\n"
    );
}

#[tokio::test]
async fn missing_read_retry_replays_path_not_found() {
    let root = temp_root("missing-read-retry");
    fs::write(root.join("NOTE.txt"), b"MARATON-INTEGRATION-23\n").unwrap();
    let mut gateway = os_gateway(&root);
    let first = gateway
        .invoke_call(
            request(
                "task-1",
                "fs.read_file",
                "call-missing-1",
                json!({"path": "NOT.txt"}),
                observe(),
            ),
            &ExecutionCancel::new(),
        )
        .await;
    assert_eq!(first.status, ExecutionStatus::Failed);
    assert!(first.handler_invoked);
    let second = gateway
        .invoke_call(
            request(
                "task-1",
                "fs.read_file",
                "call-missing-2",
                json!({"path": "NOT.txt"}),
                observe(),
            ),
            &ExecutionCancel::new(),
        )
        .await;
    let error = second.error.clone().unwrap_or_default();
    assert!(
        error.contains("path_not_found"),
        "aynı eksik okuma önceki path_not_found hatasını korumalı: status={:?} reason={} error={error} idempotency={}",
        second.status,
        second.reason,
        second.idempotency_result
    );
    assert!(
        error.contains("NOTE.txt"),
        "tekrar okuma yakın dosya adını kaybetmemeli: {error}"
    );
    assert!(!second.handler_invoked);
    assert_ne!(
        second.reason, "idempotent_uncertain_previous",
        "kesin path_not_found belirsiz önceki sonuç gibi gizlenmemeli"
    );
    assert_eq!(
        fs::read(root.join("NOTE.txt")).unwrap(),
        b"MARATON-INTEGRATION-23\n"
    );
}

#[tokio::test]
async fn empty_search_reports_nearby_file_names() {
    let root = temp_root("nearby-search");
    fs::write(root.join("NOTE.txt"), b"MARATON-INTEGRATION-23\n").unwrap();
    let mut gateway = os_gateway(&root);
    let search = gateway
        .invoke_call(
            request(
                "task-1",
                "fs.search_files",
                "call-search-typo",
                json!({"query": "NOT.txt"}),
                observe(),
            ),
            &ExecutionCancel::new(),
        )
        .await;
    assert_eq!(search.status, ExecutionStatus::Succeeded);
    let output = search.output.expect("search output");
    assert!(
        output["hits"].as_array().unwrap().is_empty(),
        "yazım hatalı sorgu tam eşleşme üretmemeli: {output}"
    );
    let nearby = output["nearby"].as_array().cloned().unwrap_or_default();
    assert!(
        nearby.iter().any(|item| item.as_str() == Some("NOTE.txt")),
        "boş arama yakın dosya adını bildirmeli: {output}"
    );
    assert_eq!(
        fs::read(root.join("NOTE.txt")).unwrap(),
        b"MARATON-INTEGRATION-23\n"
    );
}

#[test]
fn process_list_catalog_says_it_does_not_return_username() {
    let root = temp_root("process-list-catalog");
    let gateway = os_gateway(&root);
    let definition = gateway.registry().get("process.list").unwrap();
    assert!(
        definition.description.contains("kullanıcı adı vermez"),
        "process.list kullanıcı adı vermediğini söylemeli: {}",
        definition.description
    );
}
