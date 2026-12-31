use maraton_policy::{load_policy_config, PolicyEngine};
use maraton_tools::{
    install_os_catalog, ExecutionCancel, ExecutionResult, ExecutionStatus, InvokeRequest,
    ToolGateway, ToolRegistry,
};
use maraton_verification::{
    sha256_hex, CommandEvidenceCollector, Evidence, VerificationEngine, VerificationRequest,
    VerificationRule, VerificationStatus,
};
use rusqlite::{params, Connection};
use serde_json::json;
use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

fn temp_root(name: &str) -> PathBuf {
    let root = std::env::temp_dir().join(format!(
        "maraton-cmd-ev-{name}-{}",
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

fn request(task_id: &str, tool_id: &str, call_id: &str, args: serde_json::Value) -> InvokeRequest {
    InvokeRequest {
        task_id: task_id.into(),
        call_id: Some(call_id.into()),
        tool_id: tool_id.into(),
        arguments: args,
        granted_permissions: observe(),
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

async fn run_command(
    gateway: &mut ToolGateway,
    task_id: &str,
    call_id: &str,
    args: serde_json::Value,
    cancel: &ExecutionCancel,
) -> ExecutionResult {
    gateway
        .invoke_call(request(task_id, "terminal.run", call_id, args), cancel)
        .await
}

fn collect_from_execution(
    engine: &mut VerificationEngine,
    gateway: &ToolGateway,
    result: &ExecutionResult,
) -> maraton_verification::Evidence {
    let receipt = gateway
        .issue_command_receipt(result)
        .expect("gerçek yürütme makbuzu üretilemedi");
    engine
        .collect_command(&receipt)
        .expect("komut kanıtı toplanamadı")
}

fn command_rule(exit_code: i32, stdout_contains: Option<&str>) -> VerificationRule {
    VerificationRule::CommandOutput {
        expected_exit_code: exit_code,
        stdout_contains: stdout_contains.map(ToOwned::to_owned),
    }
}

fn verify_command(
    engine: &mut VerificationEngine,
    task_id: &str,
    rule: VerificationRule,
) -> maraton_verification::VerificationResult {
    engine.verify(&VerificationRequest {
        task_id: task_id.into(),
        expected_result: "komut".into(),
        actual_result: "model tamam dedi".into(),
        evidence_ids: vec![],
        rules: vec![rule],
    })
}

fn evidence_db(root: &Path) -> PathBuf {
    root.join("evidence")
        .join("index")
        .join("maraton_evidence.sqlite3")
}

fn execution_db(root: &Path) -> PathBuf {
    root.join("execution")
        .join("index")
        .join("maraton_execution.sqlite3")
}

fn rewrite_payload(root: &Path, evidence_id: &str, mutate: impl FnOnce(&mut serde_json::Value)) {
    let conn = Connection::open(evidence_db(root)).unwrap();
    let content: String = conn
        .query_row(
            "SELECT content FROM evidence WHERE evidence_id = ?1",
            params![evidence_id],
            |row| row.get(0),
        )
        .unwrap();
    let mut payload: serde_json::Value = serde_json::from_str(&content).unwrap();
    mutate(&mut payload);
    if let Some(stdout) = payload.get("stdout").and_then(|value| value.as_str()) {
        payload["stdout_hash"] = json!(sha256_hex(stdout.as_bytes()));
    }
    if let Some(stderr) = payload.get("stderr").and_then(|value| value.as_str()) {
        payload["stderr_hash"] = json!(sha256_hex(stderr.as_bytes()));
    }
    let rewritten = serde_json::to_string(&payload).unwrap();
    conn.execute(
        "UPDATE evidence SET content = ?1, content_hash = ?2 WHERE evidence_id = ?3",
        params![rewritten, sha256_hex(rewritten.as_bytes()), evidence_id],
    )
    .unwrap();
}

async fn collect_pwd(root: &Path, task_id: &str) -> (String, String) {
    let mut gateway = os_gateway(root);
    let result = run_command(
        &mut gateway,
        task_id,
        "call-pwd",
        json!({"executable": "pwd"}),
        &ExecutionCancel::new(),
    )
    .await;
    let mut engine = VerificationEngine::open_with_file_scope(root, root).unwrap();
    let evidence = collect_from_execution(&mut engine, &gateway, &result);
    (evidence.evidence_id, result.execution_id)
}

#[tokio::test]
async fn real_successful_command_verifies() {
    let root = temp_root("ok");
    let mut gateway = os_gateway(&root);
    let result = run_command(
        &mut gateway,
        "task-ok",
        "call-ok",
        json!({"executable": "pwd"}),
        &ExecutionCancel::new(),
    )
    .await;
    assert_eq!(result.status, ExecutionStatus::Succeeded);
    assert!(result.execution_performed);
    assert!(result
        .output
        .as_ref()
        .unwrap()
        .get("verified_success")
        .is_none());

    let mut engine = VerificationEngine::open_with_file_scope(&root, &root).unwrap();
    let evidence = collect_from_execution(&mut engine, &gateway, &result);
    let payload: serde_json::Value =
        serde_json::from_str(evidence.content.as_deref().unwrap()).unwrap();
    assert_eq!(payload["task_id"], "task-ok");
    assert_eq!(payload["execution_id"], result.execution_id);
    assert_eq!(payload["tool_id"], "terminal.run");
    assert!(
        payload["executable"].as_str().unwrap().contains("pwd")
            || payload["resolved_path"].as_str().is_some()
    );
    assert!(payload.get("argv_hash").and_then(|v| v.as_str()).is_some());
    assert_eq!(payload["exit_code"], 0);
    assert!(payload
        .get("stdout_hash")
        .and_then(|v| v.as_str())
        .is_some());
    assert!(payload
        .get("stderr_hash")
        .and_then(|v| v.as_str())
        .is_some());
    assert!(payload.get("started_at").and_then(|v| v.as_str()).is_some());
    assert!(payload
        .get("finished_at")
        .and_then(|v| v.as_str())
        .is_some());
    assert_eq!(payload["timed_out"], false);
    assert_eq!(payload["cancelled"], false);
    assert_eq!(
        evidence.content_hash,
        sha256_hex(evidence.content.as_deref().unwrap().as_bytes())
    );

    let verified = verify_command(&mut engine, "task-ok", command_rule(0, Some("/")));
    assert_eq!(verified.status, VerificationStatus::Verified);
    assert!(verified.verified_success);
}

#[tokio::test]
async fn real_failed_command_does_not_verify_success() {
    let root = temp_root("fail-cmd");
    let helper = compile_helper(
        &root,
        "maraton-test-fail",
        r#"
#include <stdio.h>
int main(void) { fputs("nope\n", stdout); return 7; }
"#,
    );
    let mut gateway = os_gateway(&root);
    allow(&gateway, "maraton-test-fail", helper);
    let result = run_command(
        &mut gateway,
        "task-fail",
        "call-fail",
        json!({"executable": "maraton-test-fail"}),
        &ExecutionCancel::new(),
    )
    .await;
    assert_eq!(result.status, ExecutionStatus::Succeeded);
    assert_eq!(result.output.as_ref().unwrap()["exit_code"], 7);

    let mut engine = VerificationEngine::open_with_file_scope(&root, &root).unwrap();
    collect_from_execution(&mut engine, &gateway, &result);
    let verified = verify_command(&mut engine, "task-fail", command_rule(0, Some("nope")));
    assert_eq!(verified.status, VerificationStatus::Failed);
    assert!(!verified.verified_success);
}

#[tokio::test]
async fn wrong_exit_code_fails_verification() {
    let root = temp_root("wrong-exit");
    let mut gateway = os_gateway(&root);
    let result = run_command(
        &mut gateway,
        "task-exit",
        "call-exit",
        json!({"executable": "pwd"}),
        &ExecutionCancel::new(),
    )
    .await;
    let mut engine = VerificationEngine::open_with_file_scope(&root, &root).unwrap();
    collect_from_execution(&mut engine, &gateway, &result);
    let verified = verify_command(&mut engine, "task-exit", command_rule(1, None));
    assert_eq!(verified.status, VerificationStatus::Failed);
    assert!(!verified.verified_success);
}

#[tokio::test]
async fn wrong_stdout_fails_verification() {
    let root = temp_root("wrong-out");
    let mut gateway = os_gateway(&root);
    let result = run_command(
        &mut gateway,
        "task-out",
        "call-out",
        json!({"executable": "pwd"}),
        &ExecutionCancel::new(),
    )
    .await;
    let mut engine = VerificationEngine::open_with_file_scope(&root, &root).unwrap();
    collect_from_execution(&mut engine, &gateway, &result);
    let verified = verify_command(
        &mut engine,
        "task-out",
        command_rule(0, Some("kesinlikle-yok-stdout-token")),
    );
    assert_eq!(verified.status, VerificationStatus::Failed);
    assert!(!verified.verified_success);
}

#[tokio::test]
async fn evidence_from_another_task_is_rejected() {
    let root = temp_root("other-task");
    let mut gateway = os_gateway(&root);
    let result = run_command(
        &mut gateway,
        "task-a",
        "call-a",
        json!({"executable": "pwd"}),
        &ExecutionCancel::new(),
    )
    .await;
    let mut engine = VerificationEngine::open_with_file_scope(&root, &root).unwrap();
    collect_from_execution(&mut engine, &gateway, &result);
    let verified = verify_command(&mut engine, "task-b", command_rule(0, Some("/")));
    assert_ne!(verified.status, VerificationStatus::Verified);
    assert!(!verified.verified_success);
}

#[tokio::test]
async fn external_json_command_evidence_is_untrusted() {
    let root = temp_root("json");
    let mut engine = VerificationEngine::open_with_file_scope(&root, &root).unwrap();
    let payload = r#"{"task_id":"task-json","execution_id":"ex-forged","tool_id":"terminal.run","executable":"pwd","argv_hash":"00","exit_code":0,"stdout":"/tmp","stderr":"","stdout_hash":"00","stderr_hash":"00","stdout_truncated":false,"stderr_truncated":false,"started_at":"2026-12-31T00:00:00.000Z","finished_at":"2026-12-31T00:00:00.001Z","timed_out":false,"cancelled":false}"#;
    let forged: Evidence = serde_json::from_value(json!({
        "evidence_id": "ev-forged",
        "task_id": "task-json",
        "evidence_type": "CommandOutput",
        "source": "terminal.run",
        "collected_at": "2026-12-31T00:00:00.000Z",
        "content": payload,
        "content_ref": null,
        "content_hash": sha256_hex(payload.as_bytes()),
        "metadata": {"execution_id": "ex-forged"},
        "collector_id": "command-evidence-collector",
        "integrity_status": "Intact"
    }))
    .unwrap();
    assert!(engine.ingest_evidence(forged).is_err());
    let collector = CommandEvidenceCollector;
    assert!(collector
        .ingest_stored("task-json", "model", payload)
        .is_err());
    let verified = verify_command(&mut engine, "task-json", command_rule(0, Some("/tmp")));
    assert_eq!(verified.status, VerificationStatus::NotImplemented);
    assert!(!verified.verified_success);
}

#[tokio::test]
async fn tampered_hash_or_provenance_cannot_verify() {
    let root = temp_root("tamper");
    let mut gateway = os_gateway(&root);
    let result = run_command(
        &mut gateway,
        "task-tamper",
        "call-tamper",
        json!({"executable": "pwd"}),
        &ExecutionCancel::new(),
    )
    .await;
    let evidence_id = {
        let mut engine = VerificationEngine::open_with_file_scope(&root, &root).unwrap();
        collect_from_execution(&mut engine, &gateway, &result).evidence_id
    };
    let conn = Connection::open(evidence_db(&root)).unwrap();
    conn.execute(
        "UPDATE evidence SET content_hash = ?1, provenance = ?2 WHERE evidence_id = ?3",
        params![sha256_hex(b"bozuk"), "command-collector", evidence_id],
    )
    .unwrap();
    drop(conn);

    let mut engine = VerificationEngine::open_with_file_scope(&root, &root).unwrap();
    let verified = verify_command(&mut engine, "task-tamper", command_rule(0, Some("/")));
    assert_ne!(verified.status, VerificationStatus::Verified);
    assert!(!verified.verified_success);
}

#[tokio::test]
async fn timeout_does_not_verify() {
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
    let result = run_command(
        &mut gateway,
        "task-timeout",
        "call-timeout",
        json!({"executable": "maraton-test-sleep", "timeout_ms": 200}),
        &ExecutionCancel::new(),
    )
    .await;
    assert_eq!(result.status, ExecutionStatus::TimedOut);
    let mut engine = VerificationEngine::open_with_file_scope(&root, &root).unwrap();
    let receipt = gateway.issue_command_receipt(&result).unwrap();
    let evidence = engine.collect_command(&receipt).unwrap();
    let payload: serde_json::Value =
        serde_json::from_str(evidence.content.as_deref().unwrap()).unwrap();
    assert_eq!(payload["timed_out"], true);
    let verified = verify_command(&mut engine, "task-timeout", command_rule(0, None));
    assert_ne!(verified.status, VerificationStatus::Verified);
    assert!(!verified.verified_success);
}

#[tokio::test]
async fn cancellation_does_not_verify() {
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
    let result = run_command(
        &mut gateway,
        "task-cancel",
        "call-cancel",
        json!({"executable": "maraton-test-sleep", "timeout_ms": 5000}),
        &cancel,
    )
    .await;
    assert_eq!(result.status, ExecutionStatus::Cancelled);
    let mut engine = VerificationEngine::open_with_file_scope(&root, &root).unwrap();
    if let Ok(receipt) = gateway.issue_command_receipt(&result) {
        let evidence = engine.collect_command(&receipt).unwrap();
        let payload: serde_json::Value =
            serde_json::from_str(evidence.content.as_deref().unwrap()).unwrap();
        assert_eq!(payload["cancelled"], true);
    }
    let verified = verify_command(&mut engine, "task-cancel", command_rule(0, None));
    assert_ne!(verified.status, VerificationStatus::Verified);
    assert!(!verified.verified_success);
}

#[tokio::test]
async fn truncated_output_records_explicit_metadata() {
    let root = temp_root("trunc");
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
    let result = run_command(
        &mut gateway,
        "task-trunc",
        "call-trunc",
        json!({"executable": "maraton-test-stdout", "output_limit": 128}),
        &ExecutionCancel::new(),
    )
    .await;
    assert_eq!(result.output.as_ref().unwrap()["stdout_truncated"], true);
    let mut engine = VerificationEngine::open_with_file_scope(&root, &root).unwrap();
    let evidence = collect_from_execution(&mut engine, &gateway, &result);
    let payload: serde_json::Value =
        serde_json::from_str(evidence.content.as_deref().unwrap()).unwrap();
    assert_eq!(payload["stdout_truncated"], true);
    assert_eq!(evidence.metadata["stdout_truncated"], true);
    assert_eq!(evidence.metadata["output_complete"], false);
    let stdout = payload["stdout"].as_str().unwrap();
    assert!(stdout.len() <= 128);
    assert_eq!(payload["stdout_hash"], sha256_hex(stdout.as_bytes()));
}

#[tokio::test]
async fn evidence_cannot_be_minted_without_execution() {
    let root = temp_root("no-exec");
    let mut gateway = os_gateway(&root);
    let mut engine = VerificationEngine::open_with_file_scope(&root, &root).unwrap();
    let fabricated = ExecutionResult {
        execution_id: "ex-never".into(),
        task_id: "task-none".into(),
        tool_id: "terminal.run".into(),
        call_id: Some("call-none".into()),
        status: ExecutionStatus::Succeeded,
        decision: "allow".into(),
        reason: "executed".into(),
        output: Some(json!({
            "ok": true,
            "executable": "pwd",
            "exit_code": 0,
            "stdout": "/tmp",
            "stderr": ""
        })),
        error: None,
        error_category: None,
        execution_performed: true,
        handler_invoked: true,
        side_effect_state: "applied".into(),
        duration_ms: 1,
        idempotency_result: "recorded".into(),
        approval_required: false,
        approval_result: "not_required".into(),
        risk_level: "observation".into(),
        gateway: gateway.prepare_call(maraton_tools::PrepareCall {
            tool_id: "terminal.run",
            arguments: &json!({"executable": "pwd"}),
            granted_permissions: observe(),
            approval_id: None,
            requested_risk_level: None,
            raw_model_text: None,
            policy_scope: None,
        }),
    };
    assert!(gateway.issue_command_receipt(&fabricated).is_err());
    let collector = CommandEvidenceCollector;
    assert!(collector.collect_live().is_err());
    let verified = verify_command(&mut engine, "task-none", command_rule(0, None));
    assert_eq!(verified.status, VerificationStatus::NotImplemented);
    assert!(!verified.verified_success);
}

#[tokio::test]
async fn audit_record_matches_evidence_execution_id() {
    let root = temp_root("audit");
    let mut gateway = os_gateway(&root);
    let result = run_command(
        &mut gateway,
        "task-audit",
        "call-audit",
        json!({"executable": "uname"}),
        &ExecutionCancel::new(),
    )
    .await;
    let mut engine = VerificationEngine::open_with_file_scope(&root, &root).unwrap();
    let evidence = collect_from_execution(&mut engine, &gateway, &result);
    let records = gateway.execution_audit_records().unwrap();
    let matched = records.iter().any(|record| {
        record.execution_id == result.execution_id
            && record.task_id == "task-audit"
            && record.tool_id == "terminal.run"
            && record.handler_invoked
    });
    assert!(matched, "audit kaydı execution_id ile eşleşmeli");
    assert_eq!(
        evidence.metadata["execution_id"].as_str(),
        Some(result.execution_id.as_str())
    );
    assert_eq!(evidence.metadata["task_id"].as_str(), Some("task-audit"));
    let verified = verify_command(&mut engine, "task-audit", command_rule(0, None));
    assert_eq!(verified.status, VerificationStatus::Verified);
}

#[tokio::test]
async fn persisted_command_evidence_reverifies_after_restart() {
    let root = temp_root("restart");
    collect_pwd(&root, "task-restart").await;
    let mut engine = VerificationEngine::open_with_file_scope(&root, &root).unwrap();
    let verified = verify_command(&mut engine, "task-restart", command_rule(0, Some("/")));
    assert_eq!(verified.status, VerificationStatus::Verified);
    assert!(verified.verified_success);
}

#[tokio::test]
async fn rewritten_payload_and_content_hash_cannot_verify() {
    let root = temp_root("rewrite-payload");
    let (evidence_id, _) = collect_pwd(&root, "task-rewrite").await;
    rewrite_payload(&root, &evidence_id, |payload| {
        payload["stdout"] = json!("/tampered-path\n");
        payload["exit_code"] = json!(0);
    });
    let mut engine = VerificationEngine::open_with_file_scope(&root, &root).unwrap();
    let verified = verify_command(
        &mut engine,
        "task-rewrite",
        command_rule(0, Some("/tampered-path")),
    );
    assert_ne!(verified.status, VerificationStatus::Verified);
    assert!(!verified.verified_success);
}

#[tokio::test]
async fn rewritten_stdout_and_stdout_hash_cannot_verify() {
    let root = temp_root("rewrite-stdout");
    let (evidence_id, _) = collect_pwd(&root, "task-stdout").await;
    rewrite_payload(&root, &evidence_id, |payload| {
        payload["stdout"] = json!("/sahte-stdout\n");
    });
    let mut engine = VerificationEngine::open_with_file_scope(&root, &root).unwrap();
    let verified = verify_command(
        &mut engine,
        "task-stdout",
        command_rule(0, Some("/sahte-stdout")),
    );
    assert_ne!(verified.status, VerificationStatus::Verified);
    assert!(!verified.verified_success);
}

#[tokio::test]
async fn rewritten_stderr_and_stderr_hash_cannot_verify() {
    let root = temp_root("rewrite-stderr");
    let (evidence_id, _) = collect_pwd(&root, "task-stderr").await;
    rewrite_payload(&root, &evidence_id, |payload| {
        payload["stderr"] = json!("sahte-stderr\n");
    });
    let mut engine = VerificationEngine::open_with_file_scope(&root, &root).unwrap();
    let verified = verify_command(&mut engine, "task-stderr", command_rule(0, Some("/")));
    assert_ne!(verified.status, VerificationStatus::Verified);
    assert!(!verified.verified_success);
}

#[tokio::test]
async fn rewritten_argv_hash_cannot_verify() {
    let root = temp_root("rewrite-argv");
    let (evidence_id, _) = collect_pwd(&root, "task-argv").await;
    rewrite_payload(&root, &evidence_id, |payload| {
        payload["argv_hash"] =
            json!("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa");
    });
    let mut engine = VerificationEngine::open_with_file_scope(&root, &root).unwrap();
    let verified = verify_command(&mut engine, "task-argv", command_rule(0, Some("/")));
    assert_ne!(verified.status, VerificationStatus::Verified);
    assert!(!verified.verified_success);
}

#[tokio::test]
async fn rewritten_execution_id_cannot_verify() {
    let root = temp_root("rewrite-exec");
    let (evidence_id, _) = collect_pwd(&root, "task-exec").await;
    rewrite_payload(&root, &evidence_id, |payload| {
        payload["execution_id"] = json!("ex-forged-execution");
    });
    let mut engine = VerificationEngine::open_with_file_scope(&root, &root).unwrap();
    let verified = verify_command(&mut engine, "task-exec", command_rule(0, Some("/")));
    assert_ne!(verified.status, VerificationStatus::Verified);
    assert!(!verified.verified_success);
}

#[tokio::test]
async fn rewritten_task_id_cannot_verify() {
    let root = temp_root("rewrite-task");
    let (evidence_id, _) = collect_pwd(&root, "task-orig").await;
    rewrite_payload(&root, &evidence_id, |payload| {
        payload["task_id"] = json!("task-other");
    });
    let conn = Connection::open(evidence_db(&root)).unwrap();
    conn.execute(
        "UPDATE evidence SET task_id = ?1 WHERE evidence_id = ?2",
        params!["task-other", evidence_id],
    )
    .unwrap();
    drop(conn);
    let mut engine = VerificationEngine::open_with_file_scope(&root, &root).unwrap();
    let verified = verify_command(&mut engine, "task-other", command_rule(0, Some("/")));
    assert_ne!(verified.status, VerificationStatus::Verified);
    assert!(!verified.verified_success);
}

#[tokio::test]
async fn evidence_without_audit_record_cannot_verify() {
    let root = temp_root("no-audit");
    collect_pwd(&root, "task-no-audit").await;
    let conn = Connection::open(execution_db(&root)).unwrap();
    conn.execute("DELETE FROM tool_execution_audit", [])
        .unwrap();
    drop(conn);
    let mut engine = VerificationEngine::open_with_file_scope(&root, &root).unwrap();
    let verified = verify_command(&mut engine, "task-no-audit", command_rule(0, Some("/")));
    assert_ne!(verified.status, VerificationStatus::Verified);
    assert!(!verified.verified_success);
}

#[tokio::test]
async fn mismatched_audit_payload_digest_cannot_verify() {
    let root = temp_root("digest-mismatch");
    collect_pwd(&root, "task-digest").await;
    let conn = Connection::open(execution_db(&root)).unwrap();
    let updated = conn.execute(
        "UPDATE command_execution_receipt SET payload_sha256 = ?1",
        params![sha256_hex(b"baska-payload")],
    );
    assert!(
        updated.is_ok(),
        "audit payload özeti kalıcı kayıtta tutulmalı"
    );
    drop(conn);
    let mut engine = VerificationEngine::open_with_file_scope(&root, &root).unwrap();
    let verified = verify_command(&mut engine, "task-digest", command_rule(0, Some("/")));
    assert_ne!(verified.status, VerificationStatus::Verified);
    assert!(!verified.verified_success);
}

#[tokio::test]
async fn handler_invoked_false_cannot_verify() {
    let root = temp_root("handler-false");
    collect_pwd(&root, "task-handler").await;
    let conn = Connection::open(execution_db(&root)).unwrap();
    conn.execute("UPDATE tool_execution_audit SET handler_invoked = 0", [])
        .unwrap();
    drop(conn);
    let mut engine = VerificationEngine::open_with_file_scope(&root, &root).unwrap();
    let verified = verify_command(&mut engine, "task-handler", command_rule(0, Some("/")));
    assert_ne!(verified.status, VerificationStatus::Verified);
    assert!(!verified.verified_success);
}

#[tokio::test]
async fn idempotent_replay_cannot_mint_new_command_evidence() {
    let root = temp_root("replay");
    let mut gateway = os_gateway(&root);
    let first = run_command(
        &mut gateway,
        "task-replay",
        "call-1",
        json!({"executable": "pwd"}),
        &ExecutionCancel::new(),
    )
    .await;
    let replay = run_command(
        &mut gateway,
        "task-replay",
        "call-2",
        json!({"executable": "pwd"}),
        &ExecutionCancel::new(),
    )
    .await;
    assert_eq!(replay.idempotency_result, "replayed");
    assert!(!replay.handler_invoked);
    assert_ne!(replay.execution_id, first.execution_id);
    assert!(gateway.issue_command_receipt(&replay).is_err());
    let mut engine = VerificationEngine::open_with_file_scope(&root, &root).unwrap();
    collect_from_execution(&mut engine, &gateway, &first);
    let listed = engine.list_task_evidence("task-replay").unwrap();
    assert_eq!(listed.len(), 1);
    assert_eq!(
        listed[0].metadata["execution_id"].as_str(),
        Some(first.execution_id.as_str())
    );
}

#[tokio::test]
async fn timeout_cancellation_and_uncertain_cannot_verify() {
    let root = temp_root("term-states");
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

    let timeout = run_command(
        &mut gateway,
        "task-term",
        "call-timeout",
        json!({"executable": "maraton-test-sleep", "timeout_ms": 200}),
        &ExecutionCancel::new(),
    )
    .await;
    assert_eq!(timeout.status, ExecutionStatus::TimedOut);
    let mut engine = VerificationEngine::open_with_file_scope(&root, &root).unwrap();
    if let Ok(receipt) = gateway.issue_command_receipt(&timeout) {
        let _ = engine.collect_command(&receipt);
    }
    let timeout_verified = verify_command(&mut engine, "task-term", command_rule(0, None));
    assert_ne!(timeout_verified.status, VerificationStatus::Verified);

    let cancel = ExecutionCancel::new();
    let cancel_clone = cancel.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(80)).await;
        cancel_clone.cancel();
    });
    let cancelled = run_command(
        &mut gateway,
        "task-term-cancel",
        "call-cancel",
        json!({"executable": "maraton-test-sleep", "timeout_ms": 5000}),
        &cancel,
    )
    .await;
    assert_eq!(cancelled.status, ExecutionStatus::Cancelled);
    if let Ok(receipt) = gateway.issue_command_receipt(&cancelled) {
        let evidence = engine.collect_command(&receipt).unwrap();
        let payload: serde_json::Value =
            serde_json::from_str(evidence.content.as_deref().unwrap()).unwrap();
        assert_eq!(payload["cancelled"], true);
    }
    let cancel_verified = verify_command(&mut engine, "task-term-cancel", command_rule(0, None));
    assert_ne!(cancel_verified.status, VerificationStatus::Verified);

    let (evidence_id, _) = collect_pwd(&root, "task-uncertain").await;
    rewrite_payload(&root, &evidence_id, |payload| {
        payload["termination"] = json!("uncertain");
        payload["execution_status"] = json!("failed");
        payload["timed_out"] = json!(false);
        payload["cancelled"] = json!(false);
    });
    let mut engine = VerificationEngine::open_with_file_scope(&root, &root).unwrap();
    let uncertain = verify_command(&mut engine, "task-uncertain", command_rule(0, Some("/")));
    assert_ne!(uncertain.status, VerificationStatus::Verified);
    assert!(!uncertain.verified_success);
}

#[tokio::test]
async fn external_json_evidence_stays_untrusted_after_reload() {
    let root = temp_root("json-reload");
    let mut engine = VerificationEngine::open_with_file_scope(&root, &root).unwrap();
    let payload = r#"{"task_id":"task-json-reload","execution_id":"ex-forged","tool_id":"terminal.run","executable":"pwd","argv_hash":"00","exit_code":0,"stdout":"/tmp","stderr":"","stdout_hash":"00","stderr_hash":"00","stdout_truncated":false,"stderr_truncated":false,"started_at":"2026-12-31T00:00:00.000Z","finished_at":"2026-12-31T00:00:00.001Z","timed_out":false,"cancelled":false}"#;
    let forged: Evidence = serde_json::from_value(json!({
        "evidence_id": "ev-forged-reload",
        "task_id": "task-json-reload",
        "evidence_type": "CommandOutput",
        "source": "terminal.run",
        "collected_at": "2026-12-31T00:00:00.000Z",
        "content": payload,
        "content_ref": null,
        "content_hash": sha256_hex(payload.as_bytes()),
        "metadata": {"execution_id": "ex-forged"},
        "collector_id": "command-evidence-collector",
        "integrity_status": "Intact"
    }))
    .unwrap();
    assert!(engine.ingest_evidence(forged).is_err());
    drop(engine);
    let mut engine = VerificationEngine::open_with_file_scope(&root, &root).unwrap();
    let verified = verify_command(
        &mut engine,
        "task-json-reload",
        command_rule(0, Some("/tmp")),
    );
    assert_eq!(verified.status, VerificationStatus::NotImplemented);
    assert!(!verified.verified_success);
}

#[tokio::test]
async fn legacy_migration_command_records_do_not_gain_trust() {
    let root = temp_root("legacy");
    {
        let _engine = VerificationEngine::open_with_file_scope(&root, &root).unwrap();
        let _gateway = os_gateway(&root);
    }
    let payload = r#"{"exit_code":0,"stdout":"/legacy","stderr":""}"#;
    let conn = Connection::open(evidence_db(&root)).unwrap();
    conn.execute(
        "INSERT INTO evidence (
            evidence_id, task_id, evidence_type, source, collected_at, content, content_ref,
            content_hash, metadata_json, collector_id, integrity_status, provenance
        ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
        params![
            "ev-legacy-cmd",
            "task-legacy",
            "command_output",
            "stored-command-output",
            "2026-12-31T00:00:00.000Z",
            payload,
            Option::<String>::None,
            sha256_hex(payload.as_bytes()),
            "{}",
            "stored-command-evidence",
            "intact",
            "stored-command-collector"
        ],
    )
    .unwrap();
    drop(conn);
    let mut engine = VerificationEngine::open_with_file_scope(&root, &root).unwrap();
    let verified = verify_command(&mut engine, "task-legacy", command_rule(0, Some("/legacy")));
    assert_ne!(verified.status, VerificationStatus::Verified);
    assert!(!verified.verified_success);
}

#[tokio::test]
async fn partial_audit_or_evidence_write_cannot_verify() {
    let root = temp_root("partial");
    collect_pwd(&root, "task-partial-evidence").await;
    let conn = Connection::open(evidence_db(&root)).unwrap();
    conn.execute("DELETE FROM evidence", []).unwrap();
    drop(conn);
    let mut engine = VerificationEngine::open_with_file_scope(&root, &root).unwrap();
    let missing_evidence = verify_command(
        &mut engine,
        "task-partial-evidence",
        command_rule(0, Some("/")),
    );
    assert_ne!(missing_evidence.status, VerificationStatus::Verified);

    collect_pwd(&root, "task-partial-receipt").await;
    let conn = Connection::open(execution_db(&root)).unwrap();
    let deleted = conn.execute("DELETE FROM command_execution_receipt", []);
    assert!(
        deleted.is_ok(),
        "command receipt kaydı olmadan bağ kurulamaz"
    );
    drop(conn);
    let mut engine = VerificationEngine::open_with_file_scope(&root, &root).unwrap();
    let missing_receipt = verify_command(
        &mut engine,
        "task-partial-receipt",
        command_rule(0, Some("/")),
    );
    assert_ne!(missing_receipt.status, VerificationStatus::Verified);
    assert!(!missing_receipt.verified_success);
}

#[tokio::test]
async fn second_evidence_with_different_payload_for_same_execution_is_rejected() {
    let root = temp_root("second-payload");
    let mut gateway = os_gateway(&root);
    let result = run_command(
        &mut gateway,
        "task-second",
        "call-second",
        json!({"executable": "pwd"}),
        &ExecutionCancel::new(),
    )
    .await;
    let mut engine = VerificationEngine::open_with_file_scope(&root, &root).unwrap();
    let evidence = collect_from_execution(&mut engine, &gateway, &result);
    let conn = Connection::open(evidence_db(&root)).unwrap();
    let mut payload: serde_json::Value =
        serde_json::from_str(evidence.content.as_deref().unwrap()).unwrap();
    payload["stdout"] = json!("/ikinci-payload\n");
    payload["stdout_hash"] = json!(sha256_hex(b"/ikinci-payload\n"));
    let rewritten = serde_json::to_string(&payload).unwrap();
    conn.execute(
        "INSERT INTO evidence (
            evidence_id, task_id, evidence_type, source, collected_at, content, content_ref,
            content_hash, metadata_json, collector_id, integrity_status, provenance
        ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
        params![
            "ev-second-payload",
            "task-second",
            "command_output",
            "terminal.run",
            "2026-12-31T00:00:00.000Z",
            rewritten,
            Option::<String>::None,
            sha256_hex(rewritten.as_bytes()),
            evidence.metadata.to_string(),
            "command-evidence-collector",
            "intact",
            "command-collector"
        ],
    )
    .unwrap();
    drop(conn);
    let mut engine = VerificationEngine::open_with_file_scope(&root, &root).unwrap();
    let verified = verify_command(
        &mut engine,
        "task-second",
        command_rule(0, Some("/ikinci-payload")),
    );
    assert_ne!(verified.status, VerificationStatus::Verified);
    assert!(!verified.verified_success);
}
