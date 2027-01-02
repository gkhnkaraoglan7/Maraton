use maraton_core::MaratonCore;
use maraton_tools::{ExecutionCancel, ExecutionStatus, InvokeRequest};
use serde_json::json;
use std::collections::HashSet;
use std::fs;

fn temp_root(name: &str) -> std::path::PathBuf {
    let root = std::env::temp_dir().join(format!(
        "maraton-core-skill-{name}-{}",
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
                task_id: "task-skill".into(),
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
fn production_catalog_exposes_skill_transition() {
    let root = temp_root("catalog");
    let core = MaratonCore::open_disconnected(&root).unwrap();
    let catalog = core.model_tool_catalog(observe());
    assert!(
        catalog
            .iter()
            .any(|item| item["function"]["name"] == "skill.transition"),
        "skill.transition katalogda yok"
    );
    let transition = catalog
        .iter()
        .find(|item| item["function"]["name"] == "skill.transition")
        .unwrap();
    let description = transition["function"]["description"].as_str().unwrap_or("");
    assert!(
        description.contains("verified olduktan sonra")
            && description.contains("active")
            && description.contains("evidence istemez"),
        "skill.transition verified sonrası active için evidence istemediğini söylemeli: {description}"
    );
}

#[tokio::test]
async fn untested_skill_cannot_become_active() {
    let root = temp_root("no-skip");
    let mut core = MaratonCore::open_disconnected(&root).unwrap();
    let created = invoke(
        &mut core,
        "memory.create",
        json!({
            "category": "skill",
            "title": "readme oku",
            "content": "README.md dosyasını fs.read_file ile oku"
        }),
    )
    .await;
    assert_eq!(created.status, ExecutionStatus::Succeeded);
    let memory_id = created.output.as_ref().unwrap()["memory_id"]
        .as_str()
        .unwrap()
        .to_string();
    assert_eq!(
        created.output.as_ref().unwrap()["metadata"]["skill_lifecycle"],
        "candidate"
    );

    let skipped = invoke(
        &mut core,
        "skill.transition",
        json!({"memory_id": memory_id, "new_state": "active"}),
    )
    .await;
    assert_ne!(skipped.status, ExecutionStatus::Succeeded);

    let verified_without_evidence = invoke(
        &mut core,
        "skill.transition",
        json!({"memory_id": memory_id, "new_state": "verified"}),
    )
    .await;
    assert_ne!(verified_without_evidence.status, ExecutionStatus::Succeeded);

    let testing = invoke(
        &mut core,
        "skill.transition",
        json!({"memory_id": memory_id, "new_state": "testing"}),
    )
    .await;
    assert_eq!(testing.status, ExecutionStatus::Succeeded);
    assert_eq!(
        testing.output.as_ref().unwrap()["metadata"]["skill_lifecycle"],
        "testing"
    );

    let verified = invoke(
        &mut core,
        "skill.transition",
        json!({
            "memory_id": memory_id,
            "new_state": "verified",
            "evidence": "README.md okundu ve içerik eşleşti"
        }),
    )
    .await;
    assert_eq!(verified.status, ExecutionStatus::Succeeded);

    let active = invoke(
        &mut core,
        "skill.transition",
        json!({"memory_id": memory_id, "new_state": "active"}),
    )
    .await;
    assert_eq!(active.status, ExecutionStatus::Succeeded);
    assert_eq!(
        active.output.as_ref().unwrap()["metadata"]["skill_lifecycle"],
        "active"
    );

    let rewritten = invoke(
        &mut core,
        "memory.update",
        json!({
            "memory_id": memory_id,
            "content": "MARATON-SKILL-14"
        }),
    )
    .await;
    assert_ne!(rewritten.status, ExecutionStatus::Succeeded);
    let kept = invoke(&mut core, "memory.get", json!({"memory_id": memory_id})).await;
    assert_eq!(kept.status, ExecutionStatus::Succeeded);
    assert_eq!(
        kept.output.as_ref().unwrap()["content"],
        "README.md dosyasını fs.read_file ile oku"
    );
    assert_eq!(
        kept.output.as_ref().unwrap()["metadata"]["skill_lifecycle"],
        "active"
    );
    let evidence_note = kept.output.as_ref().unwrap()["evidence_note"]
        .as_str()
        .unwrap_or("");
    assert!(
        evidence_note.contains("önceki doğrulama kanıtıdır")
            && evidence_note.contains("güncel dosya içeriği değildir"),
        "skill test_evidence güncel dosya okuması gibi sunulmamalı: {evidence_note}"
    );
    assert!(
        evidence_note.contains("prosedürdeki aracı"),
        "skill get prosedürdeki aracın bu görevde çağrılmasını söylemeli: {evidence_note}"
    );
}
