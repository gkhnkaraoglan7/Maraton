//! Python'un Rust Verification Engine'e bağlandığı tek çağrı yüzeyi.
//! Python bu kütüphane olmadan Verified üretemez.

use maraton_policy::{load_policy_config, PolicyEngine};
use maraton_tools::{
    install_browser_catalog, install_os_catalog, ExecutionCancel, ExecutionStatus, InvokeRequest,
    ToolGateway, ToolRegistry,
};
use maraton_verification::{
    Evidence, VerificationEngine, VerificationRequest, VerificationResult, VerificationStatus,
};
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::HashSet;
use std::ffi::{CStr, CString};
use std::os::raw::c_char;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

static CALL_SEQ: AtomicU64 = AtomicU64::new(1);

#[derive(Debug, Deserialize)]
struct FfiRequest {
    op: String,
    root: String,
    #[serde(default)]
    task_id: String,
    #[serde(default)]
    relative_path: Option<String>,
    #[serde(default)]
    executable: Option<String>,
    #[serde(default)]
    argv: Vec<String>,
    #[serde(default)]
    url: Option<String>,
    #[serde(default)]
    allow_loopback_for_tests: bool,
    #[serde(default)]
    request: Option<VerificationRequest>,
    #[serde(default)]
    evidence: Option<Value>,
}

pub fn dispatch_json(input: &str) -> String {
    match dispatch(input) {
        Ok(value) => value.to_string(),
        Err(error) => fail_closed(&error).to_string(),
    }
}

fn dispatch(input: &str) -> Result<Value, String> {
    let request: FfiRequest =
        serde_json::from_str(input).map_err(|err| format!("geçersiz doğrulama isteği: {err}"))?;
    let root = PathBuf::from(request.root.trim());
    if root.as_os_str().is_empty() {
        return Err("doğrulama kökü boş olamaz".into());
    }
    match request.op.as_str() {
        "collect_file" => collect_file(&root, &request),
        "collect_command" => collect_command(&root, &request),
        "collect_browser" => collect_browser(&root, &request),
        "verify" => verify(&root, &request),
        "ingest_evidence" => {
            let _ignored = request.evidence.as_ref();
            Err("Python veya dış JSON kanıtı Rust Verification Engine tarafından reddedildi".into())
        }
        "audit_records" => audit_records(&root),
        other => Err(format!("bilinmeyen doğrulama işlemi: {other}")),
    }
}

fn collect_file(root: &Path, request: &FfiRequest) -> Result<Value, String> {
    require_task_id(&request.task_id)?;
    let relative = request
        .relative_path
        .as_deref()
        .ok_or_else(|| "relative_path gerekli".to_string())?;
    let mut engine = open_engine(root)?;
    let evidence = engine
        .collect_file(&request.task_id, relative)
        .map_err(|err| err.to_string())?;
    Ok(json!({"ok": true, "evidence": evidence_json(&evidence)}))
}

fn collect_command(root: &Path, request: &FfiRequest) -> Result<Value, String> {
    let executable = request
        .executable
        .as_deref()
        .ok_or_else(|| "executable gerekli".to_string())?;
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|err| err.to_string())?;
    runtime.block_on(collect_command_async(root, request, executable))
}

async fn collect_command_async(
    root: &Path,
    request: &FfiRequest,
    executable: &str,
) -> Result<Value, String> {
    require_task_id(&request.task_id)?;
    let mut gateway = open_gateway(root, false)?;
    let seq = CALL_SEQ.fetch_add(1, Ordering::Relaxed);
    let result = gateway
        .invoke_call(
            InvokeRequest {
                task_id: request.task_id.clone(),
                call_id: Some(format!("py-cmd-{seq}")),
                tool_id: "terminal.run".into(),
                arguments: json!({
                    "executable": executable,
                    "argv": request.argv,
                }),
                granted_permissions: HashSet::from(["observe".into()]),
                approval_id: None,
                requested_risk_level: None,
                raw_model_text: None,
            },
            &ExecutionCancel::new(),
        )
        .await;
    if result.status != ExecutionStatus::Succeeded || !result.handler_invoked {
        return Err(result
            .error
            .unwrap_or_else(|| "komut yürütmesi kanıt üretemedi".into()));
    }
    let receipt = gateway.issue_command_receipt(&result)?;
    let mut engine = open_engine(root)?;
    let evidence = engine
        .collect_command(&receipt)
        .map_err(|err| err.to_string())?;
    Ok(json!({"ok": true, "evidence": evidence_json(&evidence)}))
}

fn collect_browser(root: &Path, request: &FfiRequest) -> Result<Value, String> {
    let url = request
        .url
        .as_deref()
        .ok_or_else(|| "url gerekli".to_string())?;
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|err| err.to_string())?;
    runtime.block_on(collect_browser_async(root, request, url))
}

async fn collect_browser_async(
    root: &Path,
    request: &FfiRequest,
    url: &str,
) -> Result<Value, String> {
    require_task_id(&request.task_id)?;
    let allow_loopback = cfg!(feature = "test-support") && request.allow_loopback_for_tests;
    let mut gateway = open_gateway(root, allow_loopback)?;
    let seq = CALL_SEQ.fetch_add(1, Ordering::Relaxed);
    invoke_browser(
        &mut gateway,
        &request.task_id,
        "browser.launch",
        seq,
        json!({}),
    )
    .await?;
    let nav = invoke_browser(
        &mut gateway,
        &request.task_id,
        "browser.navigate",
        seq,
        json!({"url": url, "seq": seq}),
    )
    .await;
    if let Err(error) = nav {
        let _ = invoke_browser(
            &mut gateway,
            &request.task_id,
            "browser.close",
            seq,
            json!({}),
        )
        .await;
        return Err(error);
    }
    let page = invoke_browser(
        &mut gateway,
        &request.task_id,
        "browser.get_page",
        seq,
        json!({"seq": seq}),
    )
    .await;
    let close = invoke_browser(
        &mut gateway,
        &request.task_id,
        "browser.close",
        seq,
        json!({}),
    )
    .await;
    let page = page?;
    close?;
    let receipt = gateway.issue_browser_receipt(&page).await?;
    let mut engine = open_engine(root)?;
    let evidence = engine
        .collect_browser(&receipt)
        .map_err(|err| err.to_string())?;
    Ok(json!({"ok": true, "evidence": evidence_json(&evidence)}))
}

async fn invoke_browser(
    gateway: &mut ToolGateway,
    task_id: &str,
    tool_id: &str,
    seq: u64,
    arguments: Value,
) -> Result<maraton_tools::ExecutionResult, String> {
    let result = gateway
        .invoke_call(
            InvokeRequest {
                task_id: task_id.to_string(),
                call_id: Some(format!("py-{tool_id}-{seq}")),
                tool_id: tool_id.to_string(),
                arguments,
                granted_permissions: HashSet::from(["observe".into()]),
                approval_id: None,
                requested_risk_level: None,
                raw_model_text: None,
            },
            &ExecutionCancel::new(),
        )
        .await;
    if result.status != ExecutionStatus::Succeeded {
        return Err(result.error.unwrap_or(result.reason));
    }
    Ok(result)
}

fn verify(root: &Path, request: &FfiRequest) -> Result<Value, String> {
    let verify_request = request
        .request
        .clone()
        .ok_or_else(|| "VerificationRequest gerekli".to_string())?;
    let mut engine = open_engine(root)?;
    let result = engine.verify(&verify_request);
    Ok(json!({"ok": true, "result": result_json(&result)}))
}

fn audit_records(root: &Path) -> Result<Value, String> {
    let engine = open_engine(root)?;
    let records = engine.audit_records().map_err(|err| err.to_string())?;
    Ok(json!({"ok": true, "records": records}))
}

fn require_task_id(task_id: &str) -> Result<(), String> {
    if task_id.trim().is_empty() {
        return Err("task_id boş olamaz".into());
    }
    Ok(())
}

fn open_engine(root: &Path) -> Result<VerificationEngine, String> {
    VerificationEngine::open_with_file_scope(root, root).map_err(|err| err.to_string())
}

fn open_gateway(root: &Path, allow_loopback: bool) -> Result<ToolGateway, String> {
    let mut gateway = ToolGateway::new(
        ToolRegistry::new(),
        PolicyEngine::new(load_policy_config(None, None).map_err(|err| err.0)?),
    );
    gateway.open_execution_audit(root)?;
    install_os_catalog(&mut gateway, root)?;
    install_browser_catalog(&mut gateway, root)?;
    if allow_loopback {
        gateway.allow_browser_loopback_for_tests()?;
    }
    Ok(gateway)
}

fn evidence_json(evidence: &Evidence) -> Value {
    json!({
        "evidence_id": evidence.evidence_id,
        "task_id": evidence.task_id,
        "evidence_type": evidence.evidence_type.as_str(),
        "source": evidence.source,
        "collected_at": evidence.collected_at,
        "content": evidence.content,
        "content_ref": evidence.content_ref,
        "content_hash": evidence.content_hash,
        "metadata": evidence.metadata,
        "collector_id": evidence.collector_id,
        "integrity_status": evidence.integrity_status.as_str(),
    })
}

fn result_json(result: &VerificationResult) -> Value {
    let verified = result.status == VerificationStatus::Verified && result.verified_success;
    json!({
        "status": result.status.as_str(),
        "evidence_sufficient": verified && result.evidence_sufficient,
        "verified_success": verified,
        "reason": result.reason,
        "evidence_ids": result.evidence_ids,
    })
}

fn fail_closed(error: &str) -> Value {
    json!({
        "ok": false,
        "error": error,
        "result": {
            "status": "Error",
            "evidence_sufficient": false,
            "verified_success": false,
            "reason": error,
            "evidence_ids": [],
        }
    })
}

/// # Safety
/// `input` ya null olur ya da geçerli, NUL sonlu bir C dizesini gösterir.
#[no_mangle]
pub unsafe extern "C" fn maraton_verify_call(input: *const c_char) -> *mut c_char {
    let payload = catch_unwind(AssertUnwindSafe(|| unsafe { dispatch_c(input) }))
        .unwrap_or_else(|_| fail_closed("doğrulama çağrısı kesildi").to_string());
    encode_response(&payload)
}

unsafe fn dispatch_c(input: *const c_char) -> String {
    if input.is_null() {
        return fail_closed("doğrulama isteği boş").to_string();
    }
    match CStr::from_ptr(input).to_str() {
        Ok(text) => dispatch_json(text),
        Err(_) => fail_closed("doğrulama isteği UTF-8 değil").to_string(),
    }
}

fn encode_response(payload: &str) -> *mut c_char {
    CString::new(payload)
        .or_else(|_| CString::new(fail_closed("yanıt kodlanamadı").to_string()))
        .map(CString::into_raw)
        .unwrap_or(std::ptr::null_mut())
}

/// # Safety
/// `ptr` ya null olur ya da `maraton_verify_call` tarafından üretilmiş bir işaretçidir.
#[no_mangle]
pub unsafe extern "C" fn maraton_verify_free(ptr: *mut c_char) {
    if ptr.is_null() {
        return;
    }
    drop(CString::from_raw(ptr));
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temp_root() -> PathBuf {
        let root = std::env::temp_dir().join(format!(
            "maraton-verify-ffi-{}",
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(&root).unwrap();
        root
    }

    #[test]
    fn ingest_from_json_is_rejected() {
        let root = temp_root();
        let response = dispatch_json(
            &json!({
                "op": "ingest_evidence",
                "root": root,
                "evidence": {"collector_id": "file-evidence-collector"}
            })
            .to_string(),
        );
        let value: Value = serde_json::from_str(&response).unwrap();
        assert_eq!(value["ok"], false);
        assert_eq!(value["result"]["verified_success"], false);
        assert_eq!(value["result"]["status"], "Error");
    }
}
