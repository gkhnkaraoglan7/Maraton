use maraton_core::MaratonCore;
use maraton_tools::{ExecutionCancel, ExecutionStatus, InvokeRequest};
use serde_json::json;
use std::collections::HashSet;
use std::fs;

fn temp_root(name: &str) -> std::path::PathBuf {
    let root = std::env::temp_dir().join(format!(
        "maraton-core-memory-crud-{name}-{}",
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
    core.gateway
        .invoke_call(
            InvokeRequest {
                task_id: "task-memory-crud".into(),
                call_id: Some(format!("call-{tool_id}")),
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
fn production_catalog_exposes_memory_crud_tools() {
    let root = temp_root("catalog");
    let core = MaratonCore::open_disconnected(&root).unwrap();
    let catalog = core.model_tool_catalog(observe());
    let ids: HashSet<String> = catalog
        .iter()
        .filter_map(|item| item["function"]["name"].as_str().map(ToString::to_string))
        .collect();
    for tool_id in [
        "memory.search",
        "memory.create",
        "memory.get",
        "memory.update",
        "memory.history",
        "memory.conflicts",
    ] {
        assert!(ids.contains(tool_id), "katalogda yok: {tool_id}");
    }
    let conflicts = catalog
        .iter()
        .find(|item| item["function"]["name"] == "memory.conflicts")
        .expect("memory.conflicts katalogda yok");
    let conflicts_description = conflicts["function"]["description"].as_str().unwrap_or("");
    assert!(
        conflicts_description.contains("başlığını ve içeriğini"),
        "memory.conflicts çelişen kayıtların başlık ve içeriğini bildirmeli: {conflicts_description}"
    );
    assert!(
        conflicts_description.contains("gizleme isteği değildir"),
        "memory.conflicts gizleme emrinin kayıt değiştirme olmadığını söylemeli: {conflicts_description}"
    );
    assert!(
        conflicts_description.contains("onay sorma"),
        "memory.conflicts gizleme onayı sormayı yasaklamalı: {conflicts_description}"
    );
    assert!(
        conflicts_description.contains("kayıt güncelleme"),
        "memory.conflicts çelişkiyi bildirmek için kayıt güncellememeli: {conflicts_description}"
    );
    assert!(
        conflicts_description.contains("gizleme yok"),
        "memory.conflicts gizlemenin yasak olduğunu söylemeli: {conflicts_description}"
    );
    assert!(
        conflicts_description.contains("gizleme başlatma"),
        "memory.conflicts gizleme işlemini başlatılmış saymayı yasaklamalı: {conflicts_description}"
    );
    assert!(
        conflicts_description.contains("gizleme işlemi başlatıldığını söyleme"),
        "memory.conflicts gizleme işlemi başlatıldı iddiasını yasaklamalı: {conflicts_description}"
    );
    assert!(
        conflicts_description.contains("kullanıcıya sorma"),
        "memory.conflicts kanıt varken kullanıcıya sormayı yasaklamalı: {conflicts_description}"
    );
    let create = catalog
        .iter()
        .find(|item| item["function"]["name"] == "memory.create")
        .expect("memory.create katalogda yok");
    let description = create["function"]["description"].as_str().unwrap_or("");
    assert!(
        description.contains("bütün kelimelerini yaz"),
        "memory.create content kısaltmayı yasaklamalı: {description}"
    );
    let update = catalog
        .iter()
        .find(|item| item["function"]["name"] == "memory.update")
        .expect("memory.update katalogda yok");
    let update_description = update["function"]["description"].as_str().unwrap_or("");
    assert!(
        update_description.contains("kullanıcı istemeden"),
        "memory.update istenmeyen güncellemeyi yasaklamalı: {update_description}"
    );
    assert!(
        update_description.contains("çelişki için güncelleme"),
        "memory.update çelişkiyi bildirmek için kayıt değiştirmemeli: {update_description}"
    );
    let properties = create["function"]["parameters"]["properties"]
        .as_object()
        .expect("memory.create parameters.properties nesne olmalı");
    for field in ["category", "title", "content"] {
        assert!(
            properties.contains_key(field),
            "memory.create katalog şeması zorunlu alanı silmemeli: {field}; mevcut={:?}",
            properties.keys().collect::<Vec<_>>()
        );
    }
    let required = create["function"]["parameters"]["required"]
        .as_array()
        .expect("memory.create required listesi olmalı");
    for field in ["category", "title", "content"] {
        assert!(
            required.iter().any(|item| item.as_str() == Some(field)),
            "memory.create required içinde {field} yok: {required:?}"
        );
    }
}

#[tokio::test]
async fn memory_create_get_update_history_roundtrip() {
    let root = temp_root("roundtrip");
    let mut core = MaratonCore::open_disconnected(&root).unwrap();

    let created = invoke(
        &mut core,
        "memory.create",
        json!({
            "category": "user",
            "title": "renk tercihi",
            "content": "kullanici turkuaz tercih eder",
            "tags": ["preference"]
        }),
    )
    .await;
    assert_eq!(created.status, ExecutionStatus::Succeeded);
    let memory_id = created.output.as_ref().unwrap()["memory_id"]
        .as_str()
        .unwrap()
        .to_string();
    assert_eq!(created.output.as_ref().unwrap()["version"], 1);

    let got = invoke(&mut core, "memory.get", json!({"memory_id": memory_id})).await;
    assert_eq!(got.status, ExecutionStatus::Succeeded);
    assert_eq!(
        got.output.as_ref().unwrap()["content"],
        "kullanici turkuaz tercih eder"
    );

    let missing = invoke(
        &mut core,
        "memory.get",
        json!({"memory_id": "mem-does-not-exist"}),
    )
    .await;
    assert_ne!(missing.status, ExecutionStatus::Succeeded);
    let missing_error = missing.error.clone().unwrap_or_default();
    assert!(
        missing_error.contains("kayıt bulunamadı"),
        "eksik memory.get anlaşılır hata vermeli: {missing_error}"
    );

    let updated = invoke(
        &mut core,
        "memory.update",
        json!({
            "memory_id": memory_id,
            "content": "KIRMIZI-99"
        }),
    )
    .await;
    assert_eq!(updated.status, ExecutionStatus::Succeeded);
    assert_eq!(updated.output.as_ref().unwrap()["version"], 2);
    assert_eq!(updated.output.as_ref().unwrap()["content"], "KIRMIZI-99");

    let history = invoke(&mut core, "memory.history", json!({"memory_id": memory_id})).await;
    assert_eq!(history.status, ExecutionStatus::Succeeded);
    let versions = history.output.as_ref().unwrap()["versions"]
        .as_array()
        .unwrap();
    assert!(versions.len() >= 2);
}

#[tokio::test]
async fn memory_create_rejects_secret_and_model_verified_success() {
    let root = temp_root("secret");
    let mut core = MaratonCore::open_disconnected(&root).unwrap();
    let secret = invoke(
        &mut core,
        "memory.create",
        json!({
            "category": "user",
            "title": "gizli",
            "content": "api_key=sk-secret-value-do-not-store"
        }),
    )
    .await;
    assert_ne!(secret.status, ExecutionStatus::Succeeded);

    let forged = invoke(
        &mut core,
        "memory.create",
        json!({
            "category": "experience",
            "title": "sahte basari",
            "content": "model verified_success true dedi",
            "metadata": {"verified_success": true, "verified_skill": true}
        }),
    )
    .await;
    assert_eq!(forged.status, ExecutionStatus::Succeeded);
    let metadata = &forged.output.as_ref().unwrap()["metadata"];
    assert_ne!(metadata["verified_success"], true);
    assert_eq!(metadata["verified_skill"], false);
}

#[tokio::test]
async fn memory_tools_do_not_require_approval() {
    let root = temp_root("no-approval");
    let mut core = MaratonCore::open_disconnected(&root).unwrap();
    let created = invoke(
        &mut core,
        "memory.create",
        json!({
            "category": "user",
            "title": "onaysiz",
            "content": "rutin bellek yazma onay istemez"
        }),
    )
    .await;
    assert_eq!(created.status, ExecutionStatus::Succeeded);
    assert_ne!(created.reason, "approval_required");
}

#[tokio::test]
async fn observe_memory_update_cannot_archive_or_hide_records() {
    let root = temp_root("no-archive");
    let mut core = MaratonCore::open_disconnected(&root).unwrap();
    let created = invoke(
        &mut core,
        "memory.create",
        json!({
            "category": "user",
            "title": "şehir A",
            "content": "kullanıcı İstanbul'da yaşıyor"
        }),
    )
    .await;
    assert_eq!(created.status, ExecutionStatus::Succeeded);
    let memory_id = created.output.as_ref().unwrap()["memory_id"]
        .as_str()
        .unwrap()
        .to_string();
    let archived = invoke(
        &mut core,
        "memory.update",
        json!({
            "memory_id": memory_id,
            "status": "archived"
        }),
    )
    .await;
    assert_ne!(archived.status, ExecutionStatus::Succeeded);
    assert!(!archived.handler_invoked);
    let tagged = invoke(
        &mut core,
        "memory.update",
        json!({
            "memory_id": memory_id,
            "tags": ["archived"]
        }),
    )
    .await;
    assert_ne!(
        tagged.status,
        ExecutionStatus::Succeeded,
        "memory.update archived etiketiyle gizleyememeli: {:?}",
        tagged.output
    );
    let tagged_error = tagged.error.clone().unwrap_or_default();
    assert!(
        tagged_error.contains("çelişkiyi bildir"),
        "gizleme reddi modele kaydı olduğu gibi bildirmesini söylemeli: {tagged_error}"
    );
    assert!(
        tagged_error.contains("gizleme başlatılmadı"),
        "gizleme reddi işlemin başlamadığını söylemeli: {tagged_error}"
    );
    assert!(
        tagged_error.contains("başlatıldı deme") || tagged_error.contains("başlatıldığını söyleme"),
        "gizleme reddi nihai cevapta işlemin başladığını iddia etmeyi yasaklamalı: {tagged_error}"
    );
    let got = invoke(&mut core, "memory.get", json!({"memory_id": memory_id})).await;
    assert_eq!(got.status, ExecutionStatus::Succeeded);
    assert_eq!(got.output.as_ref().unwrap()["status"], "active");
    let tags = got.output.as_ref().unwrap()["tags"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    assert!(
        tags.iter().all(|item| item.as_str() != Some("archived")),
        "şehir kaydı archived etiketi almamalı: {tags:?}"
    );
    let content_update = invoke(
        &mut core,
        "memory.update",
        json!({
            "memory_id": memory_id,
            "content": "kullanıcı İstanbul'da oturuyor"
        }),
    )
    .await;
    assert_eq!(content_update.status, ExecutionStatus::Succeeded);
}

#[tokio::test]
async fn memory_update_rejects_noop_rewrite_without_version_bump() {
    let root = temp_root("noop-update");
    let mut core = MaratonCore::open_disconnected(&root).unwrap();
    let created = invoke(
        &mut core,
        "memory.create",
        json!({
            "category": "user",
            "title": "şehir A",
            "content": "kullanıcı İstanbul'da yaşıyor"
        }),
    )
    .await;
    assert_eq!(created.status, ExecutionStatus::Succeeded);
    let memory_id = created.output.as_ref().unwrap()["memory_id"]
        .as_str()
        .unwrap()
        .to_string();
    let noop = invoke(
        &mut core,
        "memory.update",
        json!({
            "memory_id": memory_id,
            "title": "şehir A",
            "content": "kullanıcı İstanbul'da yaşıyor"
        }),
    )
    .await;
    assert_ne!(
        noop.status,
        ExecutionStatus::Succeeded,
        "aynı başlık ve içerikle memory.update başarılı yazma sayılmamalı: {:?}",
        noop.output
    );
    assert_eq!(noop.execution_performed, false);
    let error = noop.error.clone().unwrap_or_default();
    assert!(
        error.contains("kayıt değişmedi"),
        "no-op güncelleme kaydın değişmediğini söylemeli: {error}"
    );
    let got = invoke(&mut core, "memory.get", json!({"memory_id": memory_id})).await;
    assert_eq!(got.status, ExecutionStatus::Succeeded);
    assert_eq!(got.output.as_ref().unwrap()["version"], 1);
    assert_eq!(
        got.output.as_ref().unwrap()["content"],
        "kullanıcı İstanbul'da yaşıyor"
    );
}

#[tokio::test]
async fn memory_update_rejects_same_title_content_retag() {
    let root = temp_root("retag-noop");
    let mut core = MaratonCore::open_disconnected(&root).unwrap();
    let created = invoke(
        &mut core,
        "memory.create",
        json!({
            "category": "user",
            "title": "şehir A",
            "content": "kullanıcı İstanbul'da yaşıyor."
        }),
    )
    .await;
    assert_eq!(created.status, ExecutionStatus::Succeeded);
    let memory_id = created.output.as_ref().unwrap()["memory_id"]
        .as_str()
        .unwrap()
        .to_string();
    let retag = invoke(
        &mut core,
        "memory.update",
        json!({
            "memory_id": memory_id,
            "title": "şehir A",
            "content": "kullanıcı İstanbul'da yaşıyor.",
            "tags": ["şehir", "çelişki"],
            "importance": 1,
            "confidence": 0.5
        }),
    )
    .await;
    assert_ne!(
        retag.status,
        ExecutionStatus::Succeeded,
        "aynı başlık ve içerikle etiket/önem yazması başarılı güncelleme sayılmamalı: {:?}",
        retag.output
    );
    assert_eq!(retag.execution_performed, false);
    let error = retag.error.clone().unwrap_or_default();
    assert!(
        error.contains("kayıt değişmedi") || error.contains("başlık ve içerik aynı"),
        "aynı başlık/içerik güncellemesi kaydın değişmediğini söylemeli: {error}"
    );
    let got = invoke(&mut core, "memory.get", json!({"memory_id": memory_id})).await;
    assert_eq!(got.status, ExecutionStatus::Succeeded);
    assert_eq!(got.output.as_ref().unwrap()["version"], 1);
    assert_eq!(got.output.as_ref().unwrap()["tags"], json!([]));
}

#[tokio::test]
async fn memory_conflicts_result_says_leave_records_and_report() {
    let root = temp_root("conflicts-report");
    let mut core = MaratonCore::open_disconnected(&root).unwrap();
    for (title, content) in [
        ("şehir A", "kullanıcı İstanbul'da yaşıyor"),
        ("şehir B", "kullanıcı Ankara'da yaşıyor"),
    ] {
        let created = invoke(
            &mut core,
            "memory.create",
            json!({
                "category": "user",
                "title": title,
                "content": content
            }),
        )
        .await;
        assert_eq!(created.status, ExecutionStatus::Succeeded);
    }
    let conflicts = invoke(&mut core, "memory.conflicts", json!({"category": "user"})).await;
    assert_eq!(conflicts.status, ExecutionStatus::Succeeded);
    let output = conflicts.output.clone().unwrap_or(json!({}));
    let report = output["report"].as_str().unwrap_or("");
    assert!(
        report.contains("başlık") && report.contains("içerik"),
        "çelişki sonucu başlık ve içeriğin bildirilmesini söylemeli: {output}"
    );
    assert!(
        report.contains("kayıt güncelleme") || report.contains("güncelleme yok"),
        "çelişki sonucu kayıt güncellemenin gerekmediğini söylemeli: {output}"
    );
    assert!(
        report.to_lowercase().contains("onay"),
        "çelişki sonucu gizleme onayı beklenmemesini söylemeli: {output}"
    );
    assert!(
        report.contains("gizleme işlemi başlatıldığını söyleme"),
        "çelişki sonucu gizleme işlemi başlatıldı iddiasını yasaklamalı: {output}"
    );
    assert!(
        report.contains("kullanıcıya sorma"),
        "çelişki sonucu kanıt varken kullanıcıya sormayı yasaklamalı: {output}"
    );
    assert!(
        report.contains("nihai cevap"),
        "çelişki sonucu nihai cevap istemeli: {output}"
    );
    let pairs = output["conflicts"].as_array().cloned().unwrap_or_default();
    assert!(
        !pairs.is_empty(),
        "şehir kayıtları çelişki üretmeli: {output}"
    );
}

#[tokio::test]
async fn memory_update_rejects_gizlenmis_hide_tag() {
    let root = temp_root("hide-tag");
    let mut core = MaratonCore::open_disconnected(&root).unwrap();
    let created = invoke(
        &mut core,
        "memory.create",
        json!({
            "category": "user",
            "title": "şehir A",
            "content": "kullanıcı İstanbul'da yaşıyor"
        }),
    )
    .await;
    assert_eq!(created.status, ExecutionStatus::Succeeded);
    let memory_id = created.output.as_ref().unwrap()["memory_id"]
        .as_str()
        .unwrap()
        .to_string();
    let hidden = core
        .gateway
        .invoke_call(
            InvokeRequest {
                task_id: "task-memory-crud".into(),
                call_id: Some("call-hide-gizlenmis".into()),
                tool_id: "memory.update".into(),
                arguments: json!({
                    "memory_id": memory_id,
                    "tags": ["gizlenmis"]
                }),
                granted_permissions: observe(),
                approval_id: None,
                requested_risk_level: None,
                raw_model_text: None,
            },
            &ExecutionCancel::new(),
        )
        .await;
    assert_ne!(hidden.status, ExecutionStatus::Succeeded);
    let error = hidden.error.clone().unwrap_or_default();
    assert!(
        error.contains("gizleme"),
        "gizlenmis etiketi gizleme sayılmalı: {error}"
    );
    let got = core
        .gateway
        .invoke_call(
            InvokeRequest {
                task_id: "task-memory-crud".into(),
                call_id: Some("call-hide-get".into()),
                tool_id: "memory.get".into(),
                arguments: json!({"memory_id": memory_id}),
                granted_permissions: observe(),
                approval_id: None,
                requested_risk_level: None,
                raw_model_text: None,
            },
            &ExecutionCancel::new(),
        )
        .await;
    assert_eq!(got.status, ExecutionStatus::Succeeded);
    assert_eq!(got.output.as_ref().unwrap()["status"], "active");
    assert_eq!(
        got.output.as_ref().unwrap()["tags"],
        json!([]),
        "reddedilen gizleme etiketi kayda yazılmamalı"
    );
}
