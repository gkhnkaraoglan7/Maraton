use maraton_core::MaratonCore;
use maraton_memory::CreateMemory;
use maraton_tools::{ExecutionCancel, ExecutionStatus, InvokeRequest};
use serde_json::json;
use std::collections::HashSet;
use std::fs;

fn temp_root(name: &str) -> std::path::PathBuf {
    let root = std::env::temp_dir().join(format!(
        "maraton-core-learning-metrics-{name}-{}",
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
                task_id: "task-learning-metrics".into(),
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
fn production_catalog_exposes_learning_metrics() {
    let root = temp_root("catalog");
    let core = MaratonCore::open_disconnected(&root).unwrap();
    let ids: HashSet<String> = core
        .model_tool_catalog(observe())
        .into_iter()
        .filter_map(|item| item["function"]["name"].as_str().map(ToString::to_string))
        .collect();
    assert!(ids.contains("learning.metrics"));
}

#[tokio::test]
async fn learning_metrics_counts_candidate_experience_and_does_not_claim_verified_success() {
    let root = temp_root("counts");
    let mut core = MaratonCore::open_disconnected(&root).unwrap();
    core.with_memory_mut(|engine| {
        engine
            .create_memory(CreateMemory {
                category: "experience",
                title: "aday deneyim: dosya yok",
                content: "Hata: missing\nNeden: path_not_found",
                tags: &["failure".into(), "candidate".into()],
                source: "core",
                confidence: 0.6,
                importance: 40,
                metadata: Some(&json!({"verified_success": false, "cause": "path_not_found"})),
                memory_id: None,
                status: "active",
            })
            .map(|_| ())
            .map_err(|err| maraton_core::CoreError::Memory(err.to_string()))
    })
    .unwrap();

    let metrics = invoke(&mut core, "learning.metrics", json!({})).await;
    assert_eq!(metrics.status, ExecutionStatus::Succeeded);
    let output = metrics.output.as_ref().unwrap();
    assert!(output["experience_total"].as_i64().unwrap() >= 1);
    assert!(output["candidate_experience"].as_i64().unwrap() >= 1);
    assert_eq!(output["verified_success_experiences"].as_i64().unwrap(), 0);
    assert_eq!(output["policy_mutated"], false);
    assert_eq!(output["source_mutated"], false);
}
