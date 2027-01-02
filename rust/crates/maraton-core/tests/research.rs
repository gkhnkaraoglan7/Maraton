use maraton_core::MaratonCore;
use maraton_tools::{ExecutionCancel, ExecutionStatus, InvokeRequest};
use serde_json::json;
use std::collections::HashSet;
use std::fs;

fn temp_root(name: &str) -> std::path::PathBuf {
    let root = std::env::temp_dir().join(format!(
        "maraton-core-research-{name}-{}",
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
                task_id: "task-research".into(),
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

#[test]
fn production_catalog_exposes_research_tools() {
    let root = temp_root("catalog");
    let core = MaratonCore::open_disconnected(&root).unwrap();
    let ids: HashSet<String> = core
        .model_tool_catalog(observe())
        .into_iter()
        .filter_map(|item| item["function"]["name"].as_str().map(ToString::to_string))
        .collect();
    assert!(ids.contains("research.record"));
    assert!(ids.contains("research.recall"));
    let catalog = core.model_tool_catalog(observe());
    let recall = catalog
        .iter()
        .find(|item| item["function"]["name"] == "research.recall")
        .expect("research.recall katalogda yok");
    let recall_description = recall["function"]["description"].as_str().unwrap_or("");
    assert!(
        recall_description.contains("memory.search") && recall_description.contains("özeti yetmez"),
        "research.recall memory.search özetini yeterli saymamalı: {recall_description}"
    );
    let record = catalog
        .iter()
        .find(|item| item["function"]["name"] == "research.record")
        .expect("research.record katalogda yok");
    let properties = record["function"]["parameters"]["properties"]
        .as_object()
        .expect("research.record parameters.properties nesne olmalı");
    for field in ["title", "source_path", "finding"] {
        assert!(
            properties.contains_key(field),
            "research.record katalog şeması zorunlu alanı silmemeli: {field}; mevcut={:?}",
            properties.keys().collect::<Vec<_>>()
        );
    }
}

#[tokio::test]
async fn research_record_requires_existing_source_and_recall_finds_it() {
    let root = temp_root("record");
    fs::write(
        root.join("ZETA.md"),
        "ZETA-16 protokol kabul kodu ZETA-OK-16\n",
    )
    .unwrap();
    let mut core = MaratonCore::open_disconnected(&root).unwrap();

    let missing = invoke(
        &mut core,
        "research.record",
        json!({
            "title": "zeta",
            "source_path": "yok.md",
            "finding": "uydurma"
        }),
    )
    .await;
    assert_ne!(missing.status, ExecutionStatus::Succeeded);

    let recorded = invoke(
        &mut core,
        "research.record",
        json!({
            "title": "zeta protokol",
            "source_path": "ZETA.md",
            "finding": "ZETA-16 protokol kabul kodu ZETA-OK-16"
        }),
    )
    .await;
    assert_eq!(recorded.status, ExecutionStatus::Succeeded);
    let memory_id = recorded.output.as_ref().unwrap()["memory_id"]
        .as_str()
        .unwrap()
        .to_string();

    let recalled = invoke(
        &mut core,
        "research.recall",
        json!({"query": "ZETA-16 kabul"}),
    )
    .await;
    assert_eq!(recalled.status, ExecutionStatus::Succeeded);
    let hits = recalled.output.as_ref().unwrap()["hits"]
        .as_array()
        .unwrap();
    assert!(
        hits.iter().any(|hit| hit["memory_id"] == memory_id
            && hit["content"].as_str().unwrap_or("").contains("ZETA-OK-16")),
        "{hits:?}"
    );
}
