use crate::engine::MemoryEngine;
use crate::errors::MemoryError;
use crate::models::{
    portable_categories, ImportReport, MemoryRecord, MemoryStatus, EXPORT_SCHEMA_VERSION,
};
use crate::validation::{
    reject_confirmed_secrets, require_category, require_confidence, require_importance,
    require_memory_id, require_metadata, require_status, require_tags, require_text,
    resolve_under_root, utc_now, MAX_CONTENT, MAX_JSON_BYTES, MAX_TITLE,
};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::fs;
use std::path::Path;

pub fn export_memories(
    engine: &MemoryEngine,
    path: &Path,
    categories: Option<&[String]>,
    allowed_root: Option<&Path>,
) -> Result<Value, MemoryError> {
    let root = allowed_root.unwrap_or(&engine.root);
    let target = resolve_under_root(path, root)?;
    let selected = match categories {
        None | Some([]) => {
            let mut values: Vec<String> = portable_categories()
                .into_iter()
                .map(|item| item.as_str().to_string())
                .collect();
            values.sort();
            values
        }
        Some(items) => {
            let mut values = Vec::new();
            for item in items {
                values.push(require_category(item)?.as_str().to_string());
            }
            values
        }
    };
    let mut records = Vec::new();
    for category in &selected {
        let mut offset = 0;
        loop {
            let batch = engine.list_memories(Some(category), None, 100, offset)?;
            if batch.is_empty() {
                break;
            }
            for record in batch {
                if record.status != MemoryStatus::Deleted {
                    records.push(record.to_dict());
                }
            }
            offset += 100;
        }
    }
    let body = json!({
        "schema_version": EXPORT_SCHEMA_VERSION,
        "exported_at": utc_now(),
        "categories": selected,
        "records": records,
    });
    let digest = digest_value(&body);
    let mut document = body;
    document["manifest"] = json!({
        "sha256": digest,
        "record_count": document["records"].as_array().map(|items| items.len()).unwrap_or(0),
    });
    let encoded = serde_json::to_string_pretty(&document)
        .map_err(|_| MemoryError::transfer("dışa aktarma yazılamadı"))?;
    if encoded.len() > MAX_JSON_BYTES {
        return Err(MemoryError::transfer("dışa aktarma çok büyük"));
    }
    reject_unimported_overwrite(&target, &records)?;
    fs::write(&target, encoded).map_err(|_| MemoryError::transfer("dışa aktarma yazılamadı"))?;
    Ok(document)
}

fn reject_unimported_overwrite(target: &Path, new_records: &[Value]) -> Result<(), MemoryError> {
    if !target.is_file() {
        return Ok(());
    }
    let Ok(raw) = fs::read_to_string(target) else {
        return Ok(());
    };
    let Ok(existing) = serde_json::from_str::<Value>(&raw) else {
        return Ok(());
    };
    if existing.get("schema_version").and_then(Value::as_str) != Some(EXPORT_SCHEMA_VERSION) {
        return Ok(());
    }
    let Some(existing_records) = existing.get("records").and_then(Value::as_array) else {
        return Ok(());
    };
    let new_ids: std::collections::HashSet<&str> = new_records
        .iter()
        .filter_map(|item| item.get("memory_id").and_then(Value::as_str))
        .collect();
    let drops_unimported = existing_records.iter().any(|item| {
        item.get("memory_id")
            .and_then(Value::as_str)
            .is_some_and(|memory_id| !new_ids.contains(memory_id))
    });
    if drops_unimported {
        return Err(MemoryError::transfer(
            "dışa aktarma içe aktarılmamış kayıtların üzerine yazmaz",
        ));
    }
    Ok(())
}

pub fn import_memories(
    engine: &MemoryEngine,
    path: &Path,
    dry_run: bool,
    allowed_root: Option<&Path>,
) -> Result<ImportReport, MemoryError> {
    let root = allowed_root.unwrap_or(&engine.root);
    let source = resolve_under_root(path, root)?;
    let raw = fs::read_to_string(&source)
        .map_err(|_| MemoryError::transfer("içe aktarma dosyası okunamadı"))?;
    if raw.len() > MAX_JSON_BYTES {
        return Err(MemoryError::transfer("içe aktarma dosyası çok büyük"));
    }
    let document: Value =
        serde_json::from_str(&raw).map_err(|_| MemoryError::transfer("bozuk JSON"))?;
    let Some(object) = document.as_object() else {
        return Err(MemoryError::transfer("içe aktarma şeması geçersiz"));
    };
    if object.get("schema_version").and_then(Value::as_str) != Some(EXPORT_SCHEMA_VERSION) {
        return Err(MemoryError::transfer("şema sürümü geçersiz"));
    }
    let Some(manifest) = object.get("manifest").and_then(Value::as_object) else {
        return Err(MemoryError::transfer("manifest veya kayıtlar eksik"));
    };
    let Some(records) = object.get("records").and_then(Value::as_array) else {
        return Err(MemoryError::transfer("manifest veya kayıtlar eksik"));
    };
    let body = json!({
        "schema_version": object.get("schema_version"),
        "exported_at": object.get("exported_at"),
        "categories": object.get("categories"),
        "records": records,
    });
    if manifest.get("sha256").and_then(Value::as_str) != Some(digest_value(&body).as_str()) {
        return Err(MemoryError::transfer("SHA-256 uyuşmuyor"));
    }
    let mut imported = Vec::new();
    let mut conflicts = Vec::new();
    let mut rejected = Vec::new();
    let mut prepared = Vec::new();
    for item in records {
        match record_from_export(item) {
            Ok(record) => {
                if engine.memory_exists(&record.memory_id)? {
                    conflicts.push(record.memory_id);
                } else {
                    imported.push(record.memory_id.clone());
                    prepared.push(record);
                }
            }
            Err(_) => {
                let id = item
                    .get("memory_id")
                    .and_then(Value::as_str)
                    .unwrap_or("?")
                    .to_string();
                rejected.push(id);
            }
        }
    }
    if !rejected.is_empty() {
        return Ok(ImportReport {
            dry_run,
            imported: Vec::new(),
            conflicts,
            rejected,
            message: "bozuk kayıtlar reddedildi".into(),
        });
    }
    if dry_run {
        return Ok(ImportReport {
            dry_run: true,
            imported,
            conflicts,
            rejected: Vec::new(),
            message: "kayıt yazılmadı; sonraki görev dry_run=false yazabilir".into(),
        });
    }
    engine.with_transaction(|engine| {
        for record in &prepared {
            engine.insert_imported(record)?;
        }
        Ok(())
    })?;
    Ok(ImportReport {
        dry_run: false,
        imported,
        conflicts,
        rejected: Vec::new(),
        message: "içe aktarma tamamlandı".into(),
    })
}

fn record_from_export(item: &Value) -> Result<MemoryRecord, MemoryError> {
    let Some(object) = item.as_object() else {
        return Err(MemoryError::validation("kayıt nesne değil"));
    };
    let category = require_category(object.get("category").and_then(Value::as_str).unwrap_or(""))?;
    let metadata = require_metadata(object.get("metadata"))?;
    let title = require_text(
        object.get("title").and_then(Value::as_str).unwrap_or(""),
        "title",
        MAX_TITLE,
    )?;
    let content = require_text(
        object.get("content").and_then(Value::as_str).unwrap_or(""),
        "content",
        MAX_CONTENT,
    )?;
    let metadata_text = serde_json::to_string(&metadata).unwrap_or_default();
    reject_confirmed_secrets(&[&title, &content, &metadata_text])?;
    let tags = object
        .get("tags")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(|item| item.as_str().map(ToString::to_string))
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    Ok(MemoryRecord {
        memory_id: require_memory_id(
            object
                .get("memory_id")
                .and_then(Value::as_str)
                .unwrap_or(""),
        )?,
        category,
        title,
        content,
        tags: require_tags(&tags)?,
        source: require_text(
            object
                .get("source")
                .and_then(Value::as_str)
                .unwrap_or("import"),
            "source",
            120,
        )?,
        confidence: require_confidence(
            object
                .get("confidence")
                .and_then(Value::as_f64)
                .unwrap_or(-1.0),
        )?,
        created_at: require_text(
            object
                .get("created_at")
                .and_then(Value::as_str)
                .unwrap_or(""),
            "created_at",
            64,
        )?,
        updated_at: require_text(
            object
                .get("updated_at")
                .and_then(Value::as_str)
                .unwrap_or(""),
            "updated_at",
            64,
        )?,
        last_accessed_at: require_text(
            object
                .get("last_accessed_at")
                .and_then(Value::as_str)
                .or_else(|| object.get("updated_at").and_then(Value::as_str))
                .unwrap_or(""),
            "last_accessed_at",
            64,
        )?,
        access_count: object
            .get("access_count")
            .and_then(Value::as_i64)
            .unwrap_or(0),
        importance: require_importance(
            object
                .get("importance")
                .and_then(Value::as_i64)
                .unwrap_or(-1),
        )?,
        status: require_status(
            object
                .get("status")
                .and_then(Value::as_str)
                .unwrap_or(MemoryStatus::Active.as_str()),
        )?,
        version: object.get("version").and_then(Value::as_i64).unwrap_or(1),
        metadata,
    })
}

fn digest_value(payload: &Value) -> String {
    let canonical = canonical_json(payload);
    let digest = Sha256::digest(canonical.as_bytes());
    digest.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn canonical_json(value: &Value) -> String {
    let mut out = String::new();
    write_canonical(value, &mut out);
    out
}

fn write_canonical(value: &Value, out: &mut String) {
    match value {
        Value::Null => out.push_str("null"),
        Value::Bool(true) => out.push_str("true"),
        Value::Bool(false) => out.push_str("false"),
        Value::Number(number) => out.push_str(&python_number(number)),
        Value::String(text) => write_ascii_string(text, out),
        Value::Array(items) => {
            out.push('[');
            for (index, item) in items.iter().enumerate() {
                if index > 0 {
                    out.push(',');
                }
                write_canonical(item, out);
            }
            out.push(']');
        }
        Value::Object(map) => {
            let mut keys: Vec<&String> = map.keys().collect();
            keys.sort();
            out.push('{');
            for (index, key) in keys.iter().enumerate() {
                if index > 0 {
                    out.push(',');
                }
                write_ascii_string(key, out);
                out.push(':');
                if let Some(child) = map.get(*key) {
                    write_canonical(child, out);
                }
            }
            out.push('}');
        }
    }
}

fn python_number(number: &serde_json::Number) -> String {
    if let Some(value) = number.as_i64() {
        return value.to_string();
    }
    if let Some(value) = number.as_u64() {
        return value.to_string();
    }
    let value = number.as_f64().unwrap_or(0.0);
    if value.fract() == 0.0 {
        format!("{value:.1}")
    } else {
        value.to_string()
    }
}

fn write_ascii_string(text: &str, out: &mut String) {
    out.push('"');
    for ch in text.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\u{08}' => out.push_str("\\b"),
            '\u{0C}' => out.push_str("\\f"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if !c.is_ascii() || c.is_ascii_control() => {
                out.push_str(&format!("\\u{:04x}", c as u32));
            }
            c => out.push(c),
        }
    }
    out.push('"');
}
