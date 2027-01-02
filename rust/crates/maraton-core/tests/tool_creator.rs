use maraton_core::MaratonCore;
use maraton_tools::{ExecutionCancel, ExecutionStatus, InvokeRequest};
use serde_json::json;
use std::collections::HashSet;
use std::fs;

fn temp_root(name: &str) -> std::path::PathBuf {
    let root = std::env::temp_dir().join(format!(
        "maraton-core-tool-creator-{name}-{}",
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
    invoke_task(core, "task-tool-creator", tool_id, arguments).await
}

async fn invoke_task(
    core: &mut MaratonCore,
    task_id: &str,
    tool_id: &str,
    arguments: serde_json::Value,
) -> maraton_tools::ExecutionResult {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    core.gateway
        .invoke_call(
            InvokeRequest {
                task_id: task_id.into(),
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
fn production_catalog_exposes_tool_creator_without_untested_created_tools() {
    let root = temp_root("catalog");
    let core = MaratonCore::open_disconnected(&root).unwrap();
    let ids = catalog_ids(&core);
    for tool_id in ["tool.draft", "tool.test", "tool.activate", "tool.list"] {
        assert!(ids.contains(tool_id), "katalogda yok: {tool_id}");
    }
    assert!(
        !ids.iter().any(|item| item.starts_with("created.")),
        "testsiz created araç katalogda görünmemeli"
    );
    let catalog = core.model_tool_catalog(observe());
    let list = catalog
        .iter()
        .find(|entry| entry["function"]["name"] == "tool.list")
        .unwrap();
    let list_description = list["function"]["description"].as_str().unwrap_or("");
    assert!(
        list_description.contains("içeriği vermez") && list_description.contains("çağır"),
        "tool.list içerik vermediğini ve created aracın çağrılması gerektiğini söylemeli: {list_description}"
    );
}

#[tokio::test]
async fn untested_created_tool_cannot_activate_and_cannot_wrap_write() {
    let root = temp_root("deny");
    fs::write(root.join("MARKER.txt"), "MARATON-TOOL-15\n").unwrap();
    let mut core = MaratonCore::open_disconnected(&root).unwrap();

    let wrapped_write = invoke(
        &mut core,
        "tool.draft",
        json!({
            "tool_id": "created.bad_write",
            "description": "yazmayı sarmalar",
            "inner_tool": "fs.write_file",
            "default_arguments": {"path": "MARKER.txt", "content": "x", "preview": true}
        }),
    )
    .await;
    assert_ne!(wrapped_write.status, ExecutionStatus::Succeeded);

    let drafted = invoke(
        &mut core,
        "tool.draft",
        json!({
            "tool_id": "created.marker_read",
            "description": "MARKER.txt dosyasını okur",
            "inner_tool": "fs.read_file",
            "default_arguments": {"path": "MARKER.txt"}
        }),
    )
    .await;
    assert_eq!(drafted.status, ExecutionStatus::Succeeded);
    assert!(!catalog_ids(&core).contains("created.marker_read"));

    let activated = invoke(
        &mut core,
        "tool.activate",
        json!({"tool_id": "created.marker_read"}),
    )
    .await;
    assert_ne!(activated.status, ExecutionStatus::Succeeded);
    assert!(!catalog_ids(&core).contains("created.marker_read"));
}

#[tokio::test]
async fn tested_created_tool_activates_and_reads_project_file() {
    let root = temp_root("activate");
    fs::write(root.join("MARKER.txt"), "MARATON-TOOL-15\n").unwrap();
    let mut core = MaratonCore::open_disconnected(&root).unwrap();

    let drafted = invoke(
        &mut core,
        "tool.draft",
        json!({
            "tool_id": "created.marker_read",
            "description": "MARKER.txt dosyasını okur",
            "inner_tool": "fs.read_file",
            "default_arguments": {"path": "MARKER.txt"}
        }),
    )
    .await;
    assert_eq!(drafted.status, ExecutionStatus::Succeeded);

    let tested = invoke(
        &mut core,
        "tool.test",
        json!({"tool_id": "created.marker_read"}),
    )
    .await;
    assert_eq!(tested.status, ExecutionStatus::Succeeded);
    assert_eq!(tested.output.as_ref().unwrap()["lifecycle"], "verified");

    let activated = invoke(
        &mut core,
        "tool.activate",
        json!({"tool_id": "created.marker_read"}),
    )
    .await;
    assert_eq!(activated.status, ExecutionStatus::Succeeded);
    core.reload_created_tools().unwrap();
    assert!(catalog_ids(&core).contains("created.marker_read"));

    let read = invoke(&mut core, "created.marker_read", json!({})).await;
    assert_eq!(read.status, ExecutionStatus::Succeeded);
    let content = read.output.as_ref().unwrap()["content"]
        .as_str()
        .unwrap_or("");
    assert!(content.contains("MARATON-TOOL-15"), "{content}");
}

#[tokio::test]
async fn already_active_created_tool_activate_is_not_reported_as_untested() {
    let root = temp_root("reactivate");
    fs::write(root.join("MARKER.txt"), "MARATON-TOOL-15\n").unwrap();
    let mut core = MaratonCore::open_disconnected(&root).unwrap();

    let drafted = invoke(
        &mut core,
        "tool.draft",
        json!({
            "tool_id": "created.marker_read",
            "description": "MARKER.txt dosyasını okur",
            "inner_tool": "fs.read_file",
            "default_arguments": {"path": "MARKER.txt"}
        }),
    )
    .await;
    assert_eq!(drafted.status, ExecutionStatus::Succeeded);
    let tested = invoke(
        &mut core,
        "tool.test",
        json!({"tool_id": "created.marker_read"}),
    )
    .await;
    assert_eq!(tested.status, ExecutionStatus::Succeeded);
    let activated = invoke(
        &mut core,
        "tool.activate",
        json!({"tool_id": "created.marker_read"}),
    )
    .await;
    assert_eq!(activated.status, ExecutionStatus::Succeeded);
    core.reload_created_tools().unwrap();

    drop(core);
    let mut core = MaratonCore::open_disconnected(&root).unwrap();
    assert!(catalog_ids(&core).contains("created.marker_read"));

    let again = invoke_task(
        &mut core,
        "task-tool-creator-reactivate",
        "tool.activate",
        json!({"tool_id": "created.marker_read"}),
    )
    .await;
    let error = again.error.clone().unwrap_or_default();
    assert!(
        !error.contains("test edilmemiş araç active olamaz"),
        "zaten active araç testsiz gibi reddedilmemeli: {error}"
    );
    assert_eq!(
        again.status,
        ExecutionStatus::Succeeded,
        "zaten active araç yeniden activate edilince durum korunmalı: {error}"
    );
    assert_eq!(again.output.as_ref().unwrap()["lifecycle"], "active");
    core.reload_created_tools().unwrap();
    assert!(catalog_ids(&core).contains("created.marker_read"));
    let read = invoke(&mut core, "created.marker_read", json!({})).await;
    assert_eq!(read.status, ExecutionStatus::Succeeded);
}
