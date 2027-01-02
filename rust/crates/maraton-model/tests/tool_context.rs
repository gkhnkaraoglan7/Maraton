use maraton_model::{clip_tool_context, clip_tool_context_limited, ConversationContext};
use serde_json::json;

fn long_read_payload() -> String {
    let mut content = String::from("BASLANGIC-ISARETI\n");
    content.push_str(&"orta-satir\n".repeat(800));
    content.push_str("SON-ISARET-FAZ-BILGISI");
    json!({
        "execution_id": "ex-1",
        "tool_id": "fs.read_file",
        "status": "succeeded",
        "reason": "executed",
        "output": {
            "ok": true,
            "path": "docs/ROADMAP.md",
            "size": content.len(),
            "truncated": false,
            "content": content,
        },
        "error": null,
        "execution_performed": true,
    })
    .to_string()
}

#[test]
fn clipped_tool_json_stays_parseable() {
    let payload = long_read_payload();
    assert!(payload.chars().count() > 4200);
    let clipped = clip_tool_context(&payload);
    let parsed: serde_json::Value = serde_json::from_str(&clipped)
        .unwrap_or_else(|err| panic!("kısaltılmış araç çıktısı JSON olmalı: {err}; {clipped}"));
    assert_eq!(parsed["tool_id"], "fs.read_file");
    assert_eq!(parsed["status"], "succeeded");
}

#[test]
fn clipped_tool_json_keeps_head_and_tail_markers() {
    let payload = long_read_payload();
    let clipped = clip_tool_context(&payload);
    assert!(
        clipped.contains("BASLANGIC-ISARETI"),
        "dosya başı korunmalı: {clipped}"
    );
    assert!(
        clipped.contains("SON-ISARET-FAZ-BILGISI"),
        "dosya sonu korunmalı: {clipped}"
    );
}

fn wrap_read(path: &str, content: &str) -> String {
    json!({
        "execution_id": "ex-doc",
        "tool_id": "fs.read_file",
        "status": "succeeded",
        "reason": "executed",
        "output": {
            "ok": true,
            "path": path,
            "size": content.len(),
            "truncated": false,
            "content": content,
        },
        "error": null,
        "execution_performed": true,
    })
    .to_string()
}

fn repo_doc(name: &str) -> String {
    let path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../..")
        .join("docs")
        .join(name);
    std::fs::read_to_string(&path)
        .unwrap_or_else(|err| panic!("{} okunamadı: {err}", path.display()))
}

#[test]
fn clipped_architecture_keeps_module_responsibility_facts() {
    let payload = wrap_read("docs/ARCHITECTURE.md", &repo_doc("ARCHITECTURE.md"));
    assert!(payload.chars().count() > 4200);
    let clipped = clip_tool_context(&payload);
    let parsed: serde_json::Value = serde_json::from_str(&clipped)
        .unwrap_or_else(|err| panic!("ARCHITECTURE kırpması JSON kalmalı: {err}; {clipped}"));
    let content = parsed["output"]["content"].as_str().unwrap_or("");
    for needle in ["Policy Engine", "Gateway", "Memory", "ModelClient"] {
        assert!(
            content.contains(needle) || clipped.contains(needle),
            "ARCHITECTURE kırpması {needle} bilgisini korumalı: {clipped}"
        );
    }
    assert!(
        clipped.contains("yeniden okunursa özet değişmez"),
        "kırpılmış okuma yeniden okumanın özeti değiştirmeyeceğini söylemeli: {clipped}"
    );
    let heading_at = content.find("## Tek karar merkezi").unwrap_or(usize::MAX);
    let modules_at = content.find("## Modüller").unwrap_or(usize::MAX);
    assert!(
        heading_at < modules_at,
        "özet belge sırasını korumalı: {content}"
    );
    let karar_section = content.get(heading_at..modules_at).unwrap_or("");
    assert!(
        karar_section.contains("Policy") || karar_section.contains("Gateway"),
        "Tek karar merkezi bölümü Policy/Gateway cümlesini korumalı: {content}"
    );
}

#[test]
fn clipped_roadmap_keeps_phase_12_status() {
    let payload = wrap_read("docs/ROADMAP.md", &repo_doc("ROADMAP.md"));
    assert!(payload.chars().count() > 4200);
    let clipped = clip_tool_context(&payload);
    serde_json::from_str::<serde_json::Value>(&clipped)
        .unwrap_or_else(|err| panic!("ROADMAP kırpması JSON kalmalı: {err}; {clipped}"));
    assert!(
        clipped.contains("Faz 12") || clipped.contains("Computer Use"),
        "ROADMAP kırpması Faz 12 durumunu korumalı: {clipped}"
    );
    assert!(
        clipped.contains("başlatılmadı")
            || clipped.contains("planlandı")
            || clipped.contains("not_started")
            || clipped.contains("başlamaz"),
        "ROADMAP kırpması Faz 12'nin başlamadığını korumalı: {clipped}"
    );
    assert!(
        clipped.contains("Faz 12 – Computer Use") || clipped.contains("Faz 12 - Computer Use"),
        "ROADMAP kırpması Faz 12 başlığını korumalı: {clipped}"
    );
    assert!(
        clipped.contains("HEAD durumu: `not_started`")
            || clipped.contains("implementasyon başlamaz")
            || clipped.contains("Faz 12 başlatılmadı"),
        "ROADMAP kırpması Faz 12 durum satırını korumalı: {clipped}"
    );
}

fn architecture_clip_content(limit: usize) -> String {
    let payload = wrap_read("docs/ARCHITECTURE.md", &repo_doc("ARCHITECTURE.md"));
    let clipped = if limit == 4200 {
        clip_tool_context(&payload)
    } else {
        clip_tool_context_limited(&payload, limit)
    };
    let parsed: serde_json::Value = serde_json::from_str(&clipped)
        .unwrap_or_else(|err| panic!("ARCHITECTURE kırpması JSON kalmalı: {err}; {clipped}"));
    parsed["output"]["content"]
        .as_str()
        .unwrap_or("")
        .to_string()
}

fn assert_architecture_flow_and_cloud(content: &str, label: &str) {
    for needle in [
        "5. Gateway şema ve Policy uygular.",
        "7. Executor timeout ve iptal ile çalışır.",
        "9. Independent Verification çalışır.",
        "Cloud ve fallback yasaktır.",
    ] {
        assert!(
            content.contains(needle),
            "{label} mimari kırpması {needle} satırını korumalı: {content}"
        );
    }
}

#[test]
fn clipped_architecture_keeps_data_flow_and_cloud_fallback() {
    let content = architecture_clip_content(4200);
    assert_architecture_flow_and_cloud(&content, "varsayılan");
}

#[test]
fn tight_architecture_clip_keeps_data_flow_and_cloud_fallback() {
    let content = architecture_clip_content(3600);
    assert_architecture_flow_and_cloud(&content, "sıkı");
}

#[test]
fn overflow_architecture_clip_keeps_data_flow_and_cloud_fallback() {
    let content = architecture_clip_content(1600);
    assert_architecture_flow_and_cloud(&content, "taşma");
}

#[test]
fn overflow_roadmap_clip_keeps_phase_12_status() {
    let payload = wrap_read("docs/ROADMAP.md", &repo_doc("ROADMAP.md"));
    let clipped = clip_tool_context_limited(&payload, 1600);
    serde_json::from_str::<serde_json::Value>(&clipped)
        .unwrap_or_else(|err| panic!("taşma ROADMAP kırpması JSON kalmalı: {err}; {clipped}"));
    assert!(
        clipped.contains("Faz 12") || clipped.contains("Computer Use"),
        "taşma kırpması Faz 12 başlığını korumalı: {clipped}"
    );
    assert!(
        clipped.contains("not_started")
            || clipped.contains("başlatılmadı")
            || clipped.contains("implementasyon başlamaz"),
        "taşma kırpması Faz 12 durumunu korumalı: {clipped}"
    );
}

#[test]
fn tight_roadmap_clip_keeps_phase_12_status() {
    let payload = wrap_read("docs/ROADMAP.md", &repo_doc("ROADMAP.md"));
    let clipped = clip_tool_context_limited(&payload, 3600);
    serde_json::from_str::<serde_json::Value>(&clipped)
        .unwrap_or_else(|err| panic!("sıkı ROADMAP kırpması JSON kalmalı: {err}; {clipped}"));
    assert!(
        clipped.contains("Faz 12") || clipped.contains("Computer Use"),
        "sıkı kırpma Faz 12 başlığını korumalı: {clipped}"
    );
    assert!(
        clipped.contains("not_started")
            || clipped.contains("başlatılmadı")
            || clipped.contains("implementasyon başlamaz"),
        "sıkı kırpma Faz 12 durumunu korumalı: {clipped}"
    );
}

#[test]
fn repeated_file_reads_collapse_to_latest_payload() {
    let payload = wrap_read("docs/ROADMAP.md", &repo_doc("ROADMAP.md"));
    let mut context = ConversationContext::new(10240);
    context.set_system("sistem");
    context.push_user("ROADMAP oku");
    context.push_tool("call-1", "fs.read_file", &payload);
    context.push_tool("call-2", "fs.read_file", &payload);
    context.push_tool("call-3", "fs.read_file", &payload);
    context.clip_tool_outputs();
    let tools: Vec<_> = context
        .messages()
        .iter()
        .filter(|item| item.role == "tool")
        .collect();
    assert_eq!(tools.len(), 3);
    assert!(tools[0].content.contains("repeated_path_read"));
    assert!(tools[1].content.contains("repeated_path_read"));
    assert!(
        tools[2].content.contains("Faz 12") || tools[2].content.contains("Computer Use"),
        "son okuma Faz 12 durumunu korumalı: {}",
        tools[2].content
    );
    assert!(
        tools[2].content.chars().count() <= 4200,
        "son okuma varsayılan kırpma sınırında kalmalı"
    );
}

fn production_read_payload(path: &str, content: &str) -> String {
    json!({
        "execution_id": "ex-prod",
        "tool_id": "fs.read_file",
        "status": "succeeded",
        "reason": "executed",
        "output": {
            "ok": true,
            "path": path,
            "size": content.len(),
            "truncated": false,
            "content": content,
            "sha256": "abc",
            "utf8_chars": content.chars().count(),
            "ends_with_newline": content.ends_with('\n'),
            "binary": false,
        },
        "error": null,
        "error_category": null,
        "execution_performed": true,
        "handler_invoked": true,
        "side_effect_state": "applied",
    })
    .to_string()
}

#[test]
fn replay_suffix_clip_keeps_path_for_collapse() {
    let path = "/tmp/maraton-agent-roadmap-budget/docs/ROADMAP.md";
    let mut payload = production_read_payload(path, &repo_doc("ROADMAP.md"));
    payload.push_str(
        "\nBu sonuç önceki aynı çağrının tekrarıdır. Aynı araç ve argümanı tekrarlama. Elindeki sonucu değerlendir; görev bittiyse nihai cevap ver.",
    );
    let clipped = clip_tool_context(&payload);
    let parsed: serde_json::Value = serde_json::from_str(&clipped)
        .unwrap_or_else(|err| panic!("replay kırpması JSON kalmalı: {err}; {clipped}"));
    assert_eq!(parsed["tool_id"], "fs.read_file");
    assert_eq!(
        parsed["path"]
            .as_str()
            .or_else(|| parsed["output"]["path"].as_str()),
        Some(path)
    );
}

#[test]
fn production_sized_read_clip_keeps_path_for_collapse() {
    let path = "/tmp/maraton-agent-roadmap-budget/docs/ROADMAP.md";
    let payload = production_read_payload(path, &repo_doc("ROADMAP.md"));
    let clipped = clip_tool_context(&payload);
    let parsed: serde_json::Value = serde_json::from_str(&clipped)
        .unwrap_or_else(|err| panic!("üretim kırpması JSON kalmalı: {err}; {clipped}"));
    assert_eq!(parsed["tool_id"], "fs.read_file");
    assert_eq!(
        parsed["path"]
            .as_str()
            .or_else(|| parsed["output"]["path"].as_str()),
        Some(path)
    );
}

#[test]
fn tight_clip_keeps_path_so_repeated_reads_still_collapse() {
    let payload = wrap_read("docs/ROADMAP.md", &repo_doc("ROADMAP.md"));
    let clipped = clip_tool_context_limited(&payload, 1800);
    let parsed: serde_json::Value = serde_json::from_str(&clipped)
        .unwrap_or_else(|err| panic!("sıkı kırpma JSON kalmalı: {err}; {clipped}"));
    assert_eq!(parsed["tool_id"], "fs.read_file");
    assert_eq!(
        parsed["path"]
            .as_str()
            .or_else(|| parsed["output"]["path"].as_str()),
        Some("docs/ROADMAP.md")
    );

    let mut context = ConversationContext::new(10240);
    context.set_system("sistem");
    context.push_user("ROADMAP oku");
    context.push_tool("call-1", "fs.read_file", &payload);
    context.push_tool("call-2", "fs.read_file", &payload);
    context.clip_tool_outputs_limited(1800);
    let tools: Vec<_> = context
        .messages()
        .iter()
        .filter(|item| item.role == "tool")
        .collect();
    assert!(tools[0].content.contains("repeated_path_read"));
    assert!(
        tools[1].content.contains("docs/ROADMAP.md"),
        "son sıkı okuma path değerini korumalı: {}",
        tools[1].content
    );
}

#[test]
fn clipped_memory_export_keeps_portable_record_facts() {
    let mut records = Vec::new();
    records.push(json!({
        "memory_id": "mem-user-1",
        "category": "user",
        "title": "renk tercihi",
        "content": "turkuaz",
        "status": "active"
    }));
    for index in 0..24 {
        records.push(json!({
            "memory_id": format!("mem-exp-{index}"),
            "category": "experience",
            "title": format!("aday deneyim {index}"),
            "content": "Hata: path_not_found\n".repeat(40),
            "status": "active"
        }));
    }
    let payload = json!({
        "execution_id": "ex-export-1",
        "tool_id": "memory.export",
        "status": "succeeded",
        "reason": "executed",
        "output": {
            "schema_version": "maraton-memory-export-v1",
            "categories": ["user", "experience", "task", "tool", "skill", "project"],
            "manifest": {"record_count": records.len(), "sha256": "abc"},
            "records": records
        },
        "error": null,
        "execution_performed": true
    })
    .to_string();
    assert!(payload.chars().count() > 4200);
    let clipped = clip_tool_context_limited(&payload, 1600);
    let parsed: serde_json::Value = serde_json::from_str(&clipped)
        .unwrap_or_else(|err| panic!("export kırpması JSON kalmalı: {err}; {clipped}"));
    let output = parsed
        .get("output")
        .cloned()
        .unwrap_or_else(|| parsed.clone());
    let records = output
        .get("records")
        .or_else(|| parsed.get("records"))
        .and_then(|value| value.as_array())
        .cloned()
        .unwrap_or_default();
    assert!(
        records.iter().any(|item| item["content"] == "turkuaz"
            || item["content"].as_str().unwrap_or("").contains("turkuaz")),
        "kırpılmış export kullanıcı kaydını yapılandırılmış records içinde korumalı: {clipped}"
    );
    assert!(
        output.get("manifest").is_some()
            || output.get("record_count").is_some()
            || parsed.get("record_count").is_some(),
        "kırpılmış export kayıt sayısını korumalı: {clipped}"
    );
    assert_eq!(parsed["tool_id"], "memory.export");
    assert_eq!(parsed["status"], "succeeded");
}

#[test]
fn clip_tool_outputs_keeps_valid_json_in_context() {
    let mut context = ConversationContext::new(10240);
    context.set_system("sistem");
    context.push_user("dosyayı oku");
    context.push_tool("call-1", "fs.read_file", &long_read_payload());
    context.clip_tool_outputs();
    let tool = context
        .messages()
        .iter()
        .find(|item| item.role == "tool")
        .expect("tool mesajı");
    serde_json::from_str::<serde_json::Value>(&tool.content)
        .unwrap_or_else(|err| panic!("bağlamdaki tool JSON bozulmamalı: {err}"));
}

fn inventory_clip_content(limit: usize) -> String {
    let payload = production_read_payload("docs/INVENTORY.md", &repo_doc("INVENTORY.md"));
    let clipped = clip_tool_context_limited(&payload, limit);
    let parsed: serde_json::Value = serde_json::from_str(&clipped)
        .unwrap_or_else(|err| panic!("INVENTORY kırpması JSON kalmalı: {err}; {clipped}"));
    parsed["output"]["content"]
        .as_str()
        .unwrap_or("")
        .to_string()
}

fn assert_inventory_status_facts(content: &str, label: &str) {
    for needle in [
        "not_implemented",
        "API sunucusu",
        "karar vermez",
        "Faz 12 başlatılmadı",
        "Host kontrolü kapalıdır",
    ] {
        assert!(
            content.contains(needle),
            "{label} INVENTORY kırpması {needle} bilgisini korumalı: {content}"
        );
    }
}

#[test]
fn clipped_inventory_keeps_api_and_phase_status() {
    let payload = production_read_payload("docs/INVENTORY.md", &repo_doc("INVENTORY.md"));
    assert!(
        payload.chars().count() > 1600,
        "üretim INVENTORY okuması taşma kırpmasına girecek kadar uzun olmalı"
    );
    assert_inventory_status_facts(&inventory_clip_content(4200), "varsayılan");
}

#[test]
fn overflow_inventory_clip_keeps_api_and_phase_status() {
    assert_inventory_status_facts(&inventory_clip_content(1600), "taşma");
}
