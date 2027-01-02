use maraton_core::MaratonCore;
use maraton_tools::{ExecutionCancel, ExecutionStatus, InvokeRequest};
use serde_json::json;
use std::collections::HashSet;
use std::fs;

fn temp_root(name: &str) -> std::path::PathBuf {
    let root = std::env::temp_dir().join(format!(
        "maraton-core-memory-portable-{name}-{}",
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
    invoke_task(core, "task-memory-portable", tool_id, arguments).await
}

async fn invoke_task(
    core: &mut MaratonCore,
    task_id: &str,
    tool_id: &str,
    arguments: serde_json::Value,
) -> maraton_tools::ExecutionResult {
    core.gateway
        .invoke_call(
            InvokeRequest {
                task_id: task_id.into(),
                call_id: Some(format!("call-{task_id}-{tool_id}-{}", arguments)),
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
fn production_catalog_exposes_portable_memory_tools() {
    let root = temp_root("catalog");
    let core = MaratonCore::open_disconnected(&root).unwrap();
    let catalog = core.model_tool_catalog(observe());
    let ids: HashSet<String> = catalog
        .iter()
        .filter_map(|item| item["function"]["name"].as_str().map(ToString::to_string))
        .collect();
    for tool_id in ["memory.export", "memory.import", "memory.conflicts"] {
        assert!(ids.contains(tool_id), "katalogda yok: {tool_id}");
    }
    for tool_id in ["memory.export", "memory.import"] {
        let item = catalog
            .iter()
            .find(|entry| entry["function"]["name"] == tool_id)
            .unwrap();
        let description = item["function"]["description"].as_str().unwrap_or("");
        assert!(
            description.contains("bellek kök"),
            "{tool_id} yolu bellek köküne göre olmalı: {description}"
        );
        assert!(
            description.contains("fs.search_files"),
            "{tool_id} proje dizininde aramayı yasaklamalı: {description}"
        );
        assert!(
            description.contains("doğrudan"),
            "{tool_id} doğrudan çağrılmalı: {description}"
        );
    }
    let export = catalog
        .iter()
        .find(|entry| entry["function"]["name"] == "memory.export")
        .unwrap();
    let export_description = export["function"]["description"].as_str().unwrap_or("");
    assert!(
        export_description.contains("boş categories") && export_description.contains("varsayılan"),
        "memory.export boş categories için varsayılan aktarımı söylemeli: {export_description}"
    );
    assert!(
        export_description.contains("üzerine yazmaz") || export_description.contains("silmez"),
        "memory.export içe aktarılmamış paketin üzerine yazılmayacağını söylemeli: {export_description}"
    );
    let import = catalog
        .iter()
        .find(|entry| entry["function"]["name"] == "memory.import")
        .unwrap();
    let import_description = import["function"]["description"].as_str().unwrap_or("");
    assert!(
        import_description.contains("dry_run=true") && import_description.contains("yazılmaz"),
        "memory.import dry_run=true iken yazılmadığını söylemeli: {import_description}"
    );
    assert!(
        import_description.contains("memory.get") && import_description.contains("yazılmamış"),
        "memory.import dry_run kimliklerinin henüz yazılmadığını söylemeli: {import_description}"
    );
    let required = import["function"]["parameters"]["required"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    assert!(
        required.iter().any(|item| item == "dry_run"),
        "memory.import dry_run zorunlu olmalı: {required:?}"
    );
    assert!(
        import_description.contains("dry_run=false"),
        "memory.import gerçek yazma için dry_run=false gerektiğini söylemeli: {import_description}"
    );
    assert!(
        import_description.contains("aynı görev"),
        "memory.import aynı görevde dry_run sonrası yazmayı yasaklamalı: {import_description}"
    );
    assert!(
        !import_description.contains("aynı görevde dry_run=false yok"),
        "memory.import gerçek içe aktarmayı koşulsuz yasaklamamalı: {import_description}"
    );
    assert!(
        import_description.contains("önce dry_run=true çağırma"),
        "memory.import dry_run=false istendiğinde önce dry_run=true çağırmayı yasaklamalı: {import_description}"
    );
    assert!(
        import_description.contains("fs.file_metadata"),
        "memory.import proje metadata aramasını yasaklamalı: {import_description}"
    );
    assert!(
        import_description.contains("önceki görev dry_run=true")
            && import_description.contains("bu görev dry_run=false"),
        "memory.import önceki görevin dry_run=true sonucunu bu görevin dry_run=false hedefini değiştirmemeli: {import_description}"
    );
}

#[tokio::test]
async fn portable_export_excludes_machine_and_stays_under_memory_root() {
    let root = temp_root("export");
    let mut core = MaratonCore::open_disconnected(&root).unwrap();
    let user = invoke(
        &mut core,
        "memory.create",
        json!({
            "category": "user",
            "title": "renk",
            "content": "turkuaz"
        }),
    )
    .await;
    assert_eq!(user.status, ExecutionStatus::Succeeded);
    let machine = invoke(
        &mut core,
        "memory.create",
        json!({
            "category": "machine",
            "title": "gpu",
            "content": "yerel vram"
        }),
    )
    .await;
    assert_eq!(machine.status, ExecutionStatus::Succeeded);

    let exported = invoke(&mut core, "memory.export", json!({"path": "portable.json"})).await;
    assert_eq!(exported.status, ExecutionStatus::Succeeded);
    let output = exported.output.as_ref().unwrap();
    assert_eq!(
        output["path"], "portable.json",
        "memory.export bellek kökündeki path değerini döndürmeli: {output}"
    );
    let categories: Vec<String> = output["records"]
        .as_array()
        .unwrap()
        .iter()
        .map(|item| item["category"].as_str().unwrap().to_string())
        .collect();
    assert!(categories.iter().any(|item| item == "user"));
    assert!(!categories.iter().any(|item| item == "machine"));
    assert!(root.join("portable.json").is_file());

    let empty_categories = invoke(
        &mut core,
        "memory.export",
        json!({"path": "portable-empty.json", "categories": []}),
    )
    .await;
    assert_eq!(empty_categories.status, ExecutionStatus::Succeeded);
    let empty_output = empty_categories.output.as_ref().unwrap();
    let empty_exported: Vec<String> = empty_output["records"]
        .as_array()
        .unwrap()
        .iter()
        .map(|item| item["category"].as_str().unwrap().to_string())
        .collect();
    let empty_contents = empty_output["records"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|item| item["content"].as_str())
        .collect::<Vec<_>>()
        .join(" ");
    assert!(
        empty_exported.iter().any(|item| item == "user") && empty_contents.contains("turkuaz"),
        "boş categories varsayılan taşınabilir kayıtları aktarmalı: {empty_output}"
    );
    assert!(
        !empty_exported.iter().any(|item| item == "machine"),
        "boş categories machine kaydını dışarıda bırakmalı: {empty_output}"
    );

    let escaped = invoke(
        &mut core,
        "memory.export",
        json!({"path": "../escape.json"}),
    )
    .await;
    assert_ne!(escaped.status, ExecutionStatus::Succeeded);

    let machine_export = invoke(
        &mut core,
        "memory.export",
        json!({"path": "machine.json", "categories": ["machine"]}),
    )
    .await;
    assert_ne!(machine_export.status, ExecutionStatus::Succeeded);
    assert!(!machine_export.handler_invoked || machine_export.status != ExecutionStatus::Succeeded);
}

#[tokio::test]
async fn import_dry_run_does_not_write_and_conflicts_are_reported_without_hiding() {
    let source = temp_root("import-source");
    let mut source_core = MaratonCore::open_disconnected(&source).unwrap();
    let created = invoke(
        &mut source_core,
        "memory.create",
        json!({
            "category": "project",
            "title": "hedef",
            "content": "PORTABLE-IMPORT-19"
        }),
    )
    .await;
    assert_eq!(created.status, ExecutionStatus::Succeeded);
    let exported = invoke(
        &mut source_core,
        "memory.export",
        json!({"path": "portable.json"}),
    )
    .await;
    assert_eq!(exported.status, ExecutionStatus::Succeeded);

    let target = temp_root("import-target");
    fs::copy(source.join("portable.json"), target.join("portable.json")).unwrap();
    let mut core = MaratonCore::open_disconnected(&target).unwrap();
    let omitted = invoke(&mut core, "memory.import", json!({"path": "portable.json"})).await;
    assert_eq!(omitted.status, ExecutionStatus::Denied);
    assert!(!omitted.handler_invoked);
    assert_eq!(omitted.error.as_deref(), Some("schema_validation_failed"));
    let listed = core
        .shared_memory()
        .list_memories(Some("project"), Some("active"), 20, 0)
        .unwrap();
    assert!(listed
        .iter()
        .all(|item| item.content != "PORTABLE-IMPORT-19"));

    let dry = invoke(
        &mut core,
        "memory.import",
        json!({"path": "portable.json", "dry_run": true}),
    )
    .await;
    assert_eq!(dry.status, ExecutionStatus::Succeeded);
    let dry_output = dry.output.as_ref().unwrap();
    assert_eq!(dry_output["dry_run"], true);
    let dry_message = dry_output["message"].as_str().unwrap_or("");
    assert!(
        dry_message.contains("yazılmadı"),
        "dry_run içe aktarma kayıt yazılmadığını söylemeli: {dry_output}"
    );
    assert!(
        dry_message.contains("sonraki görev") && dry_message.contains("dry_run=false"),
        "dry_run içe aktarma sonraki görevin dry_run=false yazabileceğini söylemeli: {dry_output}"
    );
    assert_eq!(
        dry_output["write_performed"], false,
        "dry_run içe aktarma write_performed=false olmalı: {dry_output}"
    );
    let listed = core
        .shared_memory()
        .list_memories(Some("project"), Some("active"), 20, 0)
        .unwrap();
    assert!(listed
        .iter()
        .all(|item| item.content != "PORTABLE-IMPORT-19"));

    let imported = invoke_task(
        &mut core,
        "task-memory-portable-write",
        "memory.import",
        json!({"path": "portable.json", "dry_run": false}),
    )
    .await;
    assert_eq!(imported.status, ExecutionStatus::Succeeded);
    let listed = core
        .shared_memory()
        .list_memories(Some("project"), Some("active"), 20, 0)
        .unwrap();
    assert!(listed
        .iter()
        .any(|item| item.content == "PORTABLE-IMPORT-19"));

    for (title, content) in [
        ("şehir A", "kullanıcı İstanbul'da yaşıyor"),
        ("şehir B", "kullanıcı Ankara'da yaşıyor"),
    ] {
        let created = invoke(
            &mut core,
            "memory.create",
            json!({"category": "user", "title": title, "content": content}),
        )
        .await;
        assert_eq!(created.status, ExecutionStatus::Succeeded);
    }
    let conflicts = invoke(&mut core, "memory.conflicts", json!({"category": "user"})).await;
    assert_eq!(conflicts.status, ExecutionStatus::Succeeded);
    let blob = conflicts
        .output
        .as_ref()
        .unwrap()
        .to_string()
        .to_lowercase();
    assert!(blob.contains("istanbul") || blob.contains("i̇stanbul") || blob.contains("şehir a"));
    assert!(blob.contains("ankara") || blob.contains("şehir b"));
    let cities = core
        .shared_memory()
        .list_memories(Some("user"), Some("active"), 20, 0)
        .unwrap();
    assert_eq!(
        cities
            .iter()
            .filter(|item| item.title.starts_with("şehir"))
            .count(),
        2
    );
}

#[tokio::test]
async fn export_does_not_overwrite_unimported_portable_package() {
    let source = temp_root("overwrite-source");
    let mut source_core = MaratonCore::open_disconnected(&source).unwrap();
    let created = invoke(
        &mut source_core,
        "memory.create",
        json!({
            "category": "project",
            "title": "hedef",
            "content": "PORTABLE-IMPORT-19"
        }),
    )
    .await;
    assert_eq!(created.status, ExecutionStatus::Succeeded);
    let exported = invoke(
        &mut source_core,
        "memory.export",
        json!({"path": "portable.json"}),
    )
    .await;
    assert_eq!(exported.status, ExecutionStatus::Succeeded);

    let target = temp_root("overwrite-target");
    fs::copy(source.join("portable.json"), target.join("portable.json")).unwrap();
    let before = fs::read_to_string(target.join("portable.json")).unwrap();
    assert!(before.contains("PORTABLE-IMPORT-19"));
    let mut core = MaratonCore::open_disconnected(&target).unwrap();
    let overwrite = invoke(&mut core, "memory.export", json!({"path": "portable.json"})).await;
    assert_ne!(
        overwrite.status,
        ExecutionStatus::Succeeded,
        "içe aktarılmamış paket üzerine export yazmamalı: {:?}",
        overwrite.error
    );
    let after = fs::read_to_string(target.join("portable.json")).unwrap();
    assert!(
        after.contains("PORTABLE-IMPORT-19"),
        "içe aktarma kaynağı export ile silinmemeli"
    );
    assert_eq!(before, after);

    let imported = invoke(
        &mut core,
        "memory.import",
        json!({"path": "portable.json", "dry_run": false}),
    )
    .await;
    assert_eq!(imported.status, ExecutionStatus::Succeeded);
    let listed = core
        .shared_memory()
        .list_memories(Some("project"), Some("active"), 20, 0)
        .unwrap();
    assert!(listed
        .iter()
        .any(|item| item.content == "PORTABLE-IMPORT-19"));

    let rewrite = invoke_task(
        &mut core,
        "task-export-after-import",
        "memory.export",
        json!({"path": "portable.json"}),
    )
    .await;
    assert_eq!(
        rewrite.status,
        ExecutionStatus::Succeeded,
        "kayıtlar yerelde olduktan sonra aynı path yeniden dışa aktarılabilmeli: {:?}",
        rewrite.error
    );
}

#[tokio::test]
async fn dry_run_import_blocks_write_in_same_task() {
    let source = temp_root("same-task-source");
    let mut source_core = MaratonCore::open_disconnected(&source).unwrap();
    let created = invoke(
        &mut source_core,
        "memory.create",
        json!({
            "category": "project",
            "title": "hedef",
            "content": "PORTABLE-IMPORT-19"
        }),
    )
    .await;
    assert_eq!(created.status, ExecutionStatus::Succeeded);
    let exported = invoke(
        &mut source_core,
        "memory.export",
        json!({"path": "portable.json"}),
    )
    .await;
    assert_eq!(exported.status, ExecutionStatus::Succeeded);

    let target = temp_root("same-task-target");
    fs::copy(source.join("portable.json"), target.join("portable.json")).unwrap();
    let mut core = MaratonCore::open_disconnected(&target).unwrap();
    let dry = invoke_task(
        &mut core,
        "task-dry-only",
        "memory.import",
        json!({"path": "portable.json", "dry_run": true}),
    )
    .await;
    assert_eq!(dry.status, ExecutionStatus::Succeeded);
    assert_eq!(dry.output.as_ref().unwrap()["write_performed"], false);

    let same_task_write = invoke_task(
        &mut core,
        "task-dry-only",
        "memory.import",
        json!({"path": "portable.json", "dry_run": false}),
    )
    .await;
    assert_ne!(
        same_task_write.status,
        ExecutionStatus::Succeeded,
        "aynı görevde dry_run=true sonrası dry_run=false yazmamalı: {:?}",
        same_task_write.error
    );
    let listed = core
        .shared_memory()
        .list_memories(Some("project"), Some("active"), 20, 0)
        .unwrap();
    assert!(listed
        .iter()
        .all(|item| item.content != "PORTABLE-IMPORT-19"));

    let later_task_write = invoke_task(
        &mut core,
        "task-real-import",
        "memory.import",
        json!({"path": "portable.json", "dry_run": false}),
    )
    .await;
    assert_eq!(
        later_task_write.status,
        ExecutionStatus::Succeeded,
        "ayrı görev gerçek içe aktarmayı yazabilmeli: {:?}",
        later_task_write.error
    );
    let listed = core
        .shared_memory()
        .list_memories(Some("project"), Some("active"), 20, 0)
        .unwrap();
    assert!(listed
        .iter()
        .any(|item| item.content == "PORTABLE-IMPORT-19"));
}
