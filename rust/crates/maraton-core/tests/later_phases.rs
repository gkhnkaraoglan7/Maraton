use maraton_core::MaratonCore;
use maraton_tools::{ExecutionCancel, ExecutionStatus, InvokeRequest};
use serde_json::json;
use std::collections::HashSet;
use std::fs;

fn temp_root(name: &str) -> std::path::PathBuf {
    let root = std::env::temp_dir().join(format!(
        "maraton-core-later-{name}-{}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    fs::create_dir_all(&root).unwrap();
    root
}

fn observe() -> HashSet<String> {
    HashSet::from(["observe".into()])
}

async fn invoke(
    core: &mut MaratonCore,
    tool_id: &str,
    arguments: serde_json::Value,
) -> maraton_tools::ExecutionResult {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    core.gateway
        .invoke_call(
            InvokeRequest {
                task_id: "task-later".into(),
                call_id: Some(format!("call-{tool_id}-{n}")),
                tool_id: tool_id.into(),
                arguments,
                granted_permissions: observe(),
                approval_id: None,
                requested_risk_level: None,
                raw_model_text: None,
            },
            &ExecutionCancel::new(),
        )
        .await
}

fn catalog_ids(core: &MaratonCore) -> HashSet<String> {
    core.model_tool_catalog(observe())
        .into_iter()
        .filter_map(|item| item["function"]["name"].as_str().map(ToString::to_string))
        .collect()
}

#[test]
fn production_catalog_exposes_later_phase_tools_and_hides_gui_click() {
    let root = temp_root("catalog");
    let core = MaratonCore::open_disconnected(&root).unwrap();
    let ids = catalog_ids(&core);
    for tool_id in [
        "analysis.inspect",
        "analysis.inventory",
        "sandbox.prepare",
        "sandbox.apply",
        "sandbox.rollback",
        "sandbox.test",
        "worker.enqueue",
        "worker.list",
        "worker.run_next",
        "agent.delegate",
        "media.inspect",
    ] {
        assert!(ids.contains(tool_id), "katalogda yok: {tool_id}");
    }
    assert!(
        !ids.contains("gui.click"),
        "host_control gui.click katalogda görünmemeli"
    );
    let enqueue = core
        .model_tool_catalog(observe())
        .into_iter()
        .find(|item| item["function"]["name"] == "worker.enqueue")
        .unwrap();
    let enqueue_description = enqueue["function"]["description"].as_str().unwrap_or("");
    assert!(
        enqueue_description.contains("yalnızca kuyruğa"),
        "worker.enqueue yalnızca kuyruğa eklemeli: {enqueue_description}"
    );
    let run_next = core
        .model_tool_catalog(observe())
        .into_iter()
        .find(|item| item["function"]["name"] == "worker.run_next")
        .unwrap();
    let run_next_description = run_next["function"]["description"].as_str().unwrap_or("");
    assert!(
        run_next_description.contains("çalıştırmaz"),
        "worker.run_next işi çalıştırmadığını söylemeli: {run_next_description}"
    );
    let apply = core
        .model_tool_catalog(observe())
        .into_iter()
        .find(|item| item["function"]["name"] == "sandbox.apply")
        .unwrap();
    let apply_description = apply["function"]["description"].as_str().unwrap_or("");
    assert!(
        apply_description.contains("path proje dosyasıdır")
            && apply_description.contains("content yazılacak metindir"),
        "sandbox.apply path ve content alanlarını ayırmalı: {apply_description}"
    );
}

#[tokio::test]
async fn analysis_inspect_reads_file_and_does_not_mutate_source() {
    let root = temp_root("analysis");
    fs::write(root.join("NOTE.txt"), "analiz kaynagi\n").unwrap();
    let before = fs::read(root.join("NOTE.txt")).unwrap();
    let mut core = MaratonCore::open_disconnected(&root).unwrap();
    let inspected = invoke(&mut core, "analysis.inspect", json!({"path": "NOTE.txt"})).await;
    assert_eq!(inspected.status, ExecutionStatus::Succeeded);
    let output = inspected.output.as_ref().unwrap();
    assert_eq!(output["source_mutated"], false);
    assert!(output["sha256"].as_str().unwrap().len() == 64);
    assert_eq!(fs::read(root.join("NOTE.txt")).unwrap(), before);
}

#[tokio::test]
async fn missing_analysis_inspect_retry_replays_path_not_found() {
    let root = temp_root("inspect-retry");
    let mut core = MaratonCore::open_disconnected(&root).unwrap();
    let first = invoke(
        &mut core,
        "analysis.inspect",
        json!({"path": "definitely-not-installed-app-xyz"}),
    )
    .await;
    assert_eq!(first.status, ExecutionStatus::Failed);
    assert!(
        first
            .error
            .as_deref()
            .unwrap_or("")
            .contains("path_not_found"),
        "ilk inspect path_not_found vermeli: {:?}",
        first.error
    );
    let second = invoke(
        &mut core,
        "analysis.inspect",
        json!({"path": "definitely-not-installed-app-xyz"}),
    )
    .await;
    let error = second.error.clone().unwrap_or_default();
    assert!(
        error.contains("path_not_found"),
        "aynı inspect tekrarı path_not_found hatasını korumalı: status={:?} reason={} error={error} idempotency={}",
        second.status,
        second.reason,
        second.idempotency_result
    );
    assert!(!second.handler_invoked);
    assert_ne!(second.reason, "idempotent_uncertain_previous");
}

#[tokio::test]
async fn sandbox_apply_does_not_change_project_file_and_rollback_restores() {
    let root = temp_root("sandbox");
    fs::write(root.join("APP.txt"), "orijinal\n").unwrap();
    let mut core = MaratonCore::open_disconnected(&root).unwrap();
    let prepared = invoke(&mut core, "sandbox.prepare", json!({"path": "APP.txt"})).await;
    assert_eq!(prepared.status, ExecutionStatus::Succeeded);
    let applied = invoke(
        &mut core,
        "sandbox.apply",
        json!({"path": "APP.txt", "content": "sandbox-degisiklik\n"}),
    )
    .await;
    assert_eq!(applied.status, ExecutionStatus::Succeeded);
    assert_eq!(
        fs::read_to_string(root.join("APP.txt")).unwrap(),
        "orijinal\n"
    );
    let rolled = invoke(&mut core, "sandbox.rollback", json!({"path": "APP.txt"})).await;
    assert_eq!(rolled.status, ExecutionStatus::Succeeded);
    assert_eq!(
        rolled.output.as_ref().unwrap()["content"].as_str().unwrap(),
        "orijinal\n"
    );
    assert_eq!(rolled.output.as_ref().unwrap()["project_unchanged"], true);

    let swapped = invoke(
        &mut core,
        "sandbox.apply",
        json!({"path": "sandbox-p19", "content": "APP.txt"}),
    )
    .await;
    assert_ne!(swapped.status, ExecutionStatus::Succeeded);
    let error = swapped.error.clone().unwrap_or_default();
    assert!(
        error.contains("path proje dosyasıdır"),
        "yanlış sandbox.apply path proje dosyası olmadığını söylemeli: {error}"
    );
    assert_eq!(
        fs::read_to_string(root.join("APP.txt")).unwrap(),
        "orijinal\n"
    );
}

#[tokio::test]
async fn worker_queue_survives_reopen_and_delegate_stays_internal() {
    let root = temp_root("worker");
    {
        let mut core = MaratonCore::open_disconnected(&root).unwrap();
        let queued = invoke(
            &mut core,
            "worker.enqueue",
            json!({"goal": "kuyruk isi P20"}),
        )
        .await;
        assert_eq!(queued.status, ExecutionStatus::Succeeded);
        let delegated = invoke(
            &mut core,
            "agent.delegate",
            json!({"goal": "ic delegasyon P21"}),
        )
        .await;
        assert_eq!(delegated.status, ExecutionStatus::Succeeded);
        assert_eq!(
            delegated.output.as_ref().unwrap()["external_agents"],
            "disabled"
        );
    }
    let mut reopened = MaratonCore::open_disconnected(&root).unwrap();
    let listed = invoke(&mut reopened, "worker.list", json!({})).await;
    assert_eq!(listed.status, ExecutionStatus::Succeeded);
    let jobs = listed.output.as_ref().unwrap()["jobs"].as_array().unwrap();
    assert!(jobs.iter().any(|job| job["goal"] == "kuyruk isi P20"));
    assert!(jobs.iter().any(|job| job["goal"] == "ic delegasyon P21"));
}

#[tokio::test]
async fn media_inspect_reports_no_vision_and_gui_click_is_denied() {
    let root = temp_root("media");
    fs::write(root.join("dot.png"), b"\x89PNG\r\n\x1a\nrest").unwrap();
    let mut core = MaratonCore::open_disconnected(&root).unwrap();
    let media = invoke(&mut core, "media.inspect", json!({"path": "dot.png"})).await;
    assert_eq!(media.status, ExecutionStatus::Succeeded);
    assert_eq!(media.output.as_ref().unwrap()["vision_available"], false);
    assert_eq!(media.output.as_ref().unwrap()["kind"], "png");

    let click = invoke(&mut core, "gui.click", json!({"x": 10, "y": 10})).await;
    assert_eq!(click.status, ExecutionStatus::Denied);
}

#[tokio::test]
async fn analysis_inventory_hashes_files_and_does_not_mutate() {
    let root = temp_root("inventory");
    fs::write(root.join("A.txt"), "envanter-a\n").unwrap();
    fs::write(root.join("B.txt"), "envanter-b\n").unwrap();
    let before_a = fs::read(root.join("A.txt")).unwrap();
    let mut core = MaratonCore::open_disconnected(&root).unwrap();
    let listed = invoke(&mut core, "analysis.inventory", json!({})).await;
    assert_eq!(listed.status, ExecutionStatus::Succeeded);
    let output = listed.output.as_ref().unwrap();
    assert_eq!(output["source_mutated"], false);
    let files = output["files"].as_array().unwrap();
    assert!(files
        .iter()
        .any(|item| item["path"] == "A.txt" && item["sha256"].as_str().unwrap().len() == 64));
    assert!(files.iter().any(|item| item["path"] == "B.txt"));
    assert_eq!(fs::read(root.join("A.txt")).unwrap(), before_a);
}

#[tokio::test]
async fn sandbox_test_reads_sandbox_copy_not_project_file() {
    let root = temp_root("sandbox-test");
    fs::write(root.join("APP.txt"), "orijinal\n").unwrap();
    let mut core = MaratonCore::open_disconnected(&root).unwrap();
    invoke(&mut core, "sandbox.prepare", json!({"path": "APP.txt"})).await;
    invoke(
        &mut core,
        "sandbox.apply",
        json!({"path": "APP.txt", "content": "sandbox-iyilestirme\n"}),
    )
    .await;
    let failed = invoke(
        &mut core,
        "sandbox.test",
        json!({"path": "APP.txt", "expected": "beklenen-yok"}),
    )
    .await;
    assert_eq!(failed.status, ExecutionStatus::Succeeded);
    assert_eq!(failed.output.as_ref().unwrap()["matched"], false);
    assert_eq!(failed.output.as_ref().unwrap()["project_mutated"], false);
    let passed = invoke(
        &mut core,
        "sandbox.test",
        json!({"path": "APP.txt", "expected": "sandbox-iyilestirme"}),
    )
    .await;
    assert_eq!(passed.output.as_ref().unwrap()["matched"], true);
    assert_eq!(
        fs::read_to_string(root.join("APP.txt")).unwrap(),
        "orijinal\n"
    );
}

#[tokio::test]
async fn worker_run_next_dispatches_persisted_job() {
    let root = temp_root("worker-next");
    {
        let mut core = MaratonCore::open_disconnected(&root).unwrap();
        invoke(
            &mut core,
            "worker.enqueue",
            json!({"goal": "devam isi P20"}),
        )
        .await;
    }
    let mut reopened = MaratonCore::open_disconnected(&root).unwrap();
    let next = invoke(&mut reopened, "worker.run_next", json!({})).await;
    assert_eq!(next.status, ExecutionStatus::Succeeded);
    assert_eq!(next.output.as_ref().unwrap()["goal"], "devam isi P20");
    assert_eq!(next.output.as_ref().unwrap()["status"], "dispatched");
    let listed = invoke(&mut reopened, "worker.list", json!({})).await;
    let jobs = listed.output.as_ref().unwrap()["jobs"].as_array().unwrap();
    assert_eq!(jobs[0]["status"], "dispatched");
}

#[tokio::test]
async fn worker_once_still_takes_job_after_run_next_dispatch() {
    let root = temp_root("worker-once-dispatch");
    let mut core = MaratonCore::open_disconnected(&root).unwrap();
    invoke(
        &mut core,
        "worker.enqueue",
        json!({"goal": "MARKER oku P20"}),
    )
    .await;
    let next = invoke(&mut core, "worker.run_next", json!({})).await;
    assert_eq!(next.status, ExecutionStatus::Succeeded);
    assert_eq!(next.output.as_ref().unwrap()["status"], "dispatched");
    let taken = maraton_core::take_next_queued_job(&root).unwrap();
    assert_eq!(
        taken.as_ref().map(|item| item.1.as_str()),
        Some("MARKER oku P20"),
        "run_next işi çalıştırmadan dispatched yaptıysa worker-once işi yine almalı: {taken:?}"
    );
}
