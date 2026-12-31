use crate::errors::MemoryError;
use crate::models::{MemoryCategory, MemoryStatus, SkillLifecycle, IMPORTANCE_MAX, IMPORTANCE_MIN};
use chrono::{SecondsFormat, Utc};
use regex::Regex;
use serde_json::Value;
use std::path::{Component, Path, PathBuf};
use std::sync::OnceLock;

pub const MAX_TITLE: usize = 200;
pub const MAX_CONTENT: usize = 256_000;
pub const MAX_METADATA_BYTES: usize = 32_000;
pub const MAX_TAG: usize = 64;
pub const MAX_TAGS: usize = 32;
pub const MAX_JSON_BYTES: usize = 5_000_000;

pub fn utc_now() -> String {
    Utc::now().to_rfc3339_opts(SecondsFormat::Secs, false)
}

pub fn require_category(value: &str) -> Result<MemoryCategory, MemoryError> {
    MemoryCategory::parse(value).ok_or_else(|| MemoryError::validation("geçersiz kategori"))
}

pub fn require_status(value: &str) -> Result<MemoryStatus, MemoryError> {
    MemoryStatus::parse(value).ok_or_else(|| MemoryError::validation("geçersiz status"))
}

pub fn require_memory_id(value: &str) -> Result<String, MemoryError> {
    static RE: OnceLock<Regex> = OnceLock::new();
    let re = RE.get_or_init(|| Regex::new(r"^[A-Za-z0-9._:-]{1,128}$").unwrap());
    if re.is_match(value) {
        Ok(value.to_string())
    } else {
        Err(MemoryError::validation("geçersiz memory_id"))
    }
}

pub fn require_text(value: &str, field: &str, max_len: usize) -> Result<String, MemoryError> {
    let text = if field == "content" {
        value.to_string()
    } else {
        value.trim().to_string()
    };
    if text.trim().is_empty() {
        return Err(MemoryError::validation(format!("{field} boş olamaz")));
    }
    if value.len() > max_len {
        return Err(MemoryError::validation(format!("{field} çok uzun")));
    }
    Ok(if field == "content" {
        value.to_string()
    } else {
        text
    })
}

pub fn require_tags(value: &[String]) -> Result<Vec<String>, MemoryError> {
    if value.len() > MAX_TAGS {
        return Err(MemoryError::validation("çok fazla etiket"));
    }
    let mut tags = Vec::new();
    for item in value {
        if item.trim().is_empty() || item.len() > MAX_TAG {
            return Err(MemoryError::validation("geçersiz etiket"));
        }
        tags.push(item.trim().to_string());
    }
    Ok(tags)
}

pub fn require_confidence(value: f64) -> Result<f64, MemoryError> {
    if !(0.0..=1.0).contains(&value) {
        return Err(MemoryError::validation("geçersiz confidence"));
    }
    Ok(value)
}

pub fn require_importance(value: i64) -> Result<i64, MemoryError> {
    if !(IMPORTANCE_MIN..=IMPORTANCE_MAX).contains(&value) {
        return Err(MemoryError::validation("geçersiz importance"));
    }
    Ok(value)
}

pub fn require_metadata(value: Option<&Value>) -> Result<Value, MemoryError> {
    let metadata = match value {
        None => Value::Object(Default::default()),
        Some(Value::Object(map)) => Value::Object(map.clone()),
        Some(_) => return Err(MemoryError::validation("metadata nesne olmalıdır")),
    };
    let encoded =
        serde_json::to_vec(&metadata).map_err(|_| MemoryError::validation("geçersiz metadata"))?;
    if encoded.len() > MAX_METADATA_BYTES {
        return Err(MemoryError::validation("metadata çok büyük"));
    }
    Ok(metadata)
}

pub fn inspect_secrets(parts: &[&str]) -> Option<&'static str> {
    let blob = parts.join("\n");
    static CLEAR: OnceLock<Regex> = OnceLock::new();
    static BEARER: OnceLock<Regex> = OnceLock::new();
    static UNCERTAIN: OnceLock<Regex> = OnceLock::new();
    let clear = CLEAR.get_or_init(|| {
        Regex::new(r"(?i)\b(api[_-]?key|secret|password|passwd|token)\b\s*[:=]\s*\S+").unwrap()
    });
    let bearer =
        BEARER.get_or_init(|| Regex::new(r"(?i)\bbearer\s+[A-Za-z0-9\-._~+/]+=*").unwrap());
    let uncertain = UNCERTAIN.get_or_init(|| {
        Regex::new(r"(?i)\b(api[_-]?key|secret|password|passwd|token|credential)\b").unwrap()
    });
    if clear.is_match(&blob) || bearer.is_match(&blob) {
        return Some("confirmed");
    }
    if uncertain.is_match(&blob) {
        return Some("uncertain");
    }
    None
}

pub fn reject_confirmed_secrets(parts: &[&str]) -> Result<Option<&'static str>, MemoryError> {
    let finding = inspect_secrets(parts);
    if finding == Some("confirmed") {
        return Err(MemoryError::validation("olası sır otomatik kaydedilemez"));
    }
    Ok(finding)
}

pub fn fts_query(text: &str) -> Option<String> {
    static RE: OnceLock<Regex> = OnceLock::new();
    let re = RE.get_or_init(|| Regex::new(r"\w+").unwrap());
    let tokens: Vec<String> = re
        .find_iter(text)
        .map(|item| format!("\"{}\"", item.as_str()))
        .collect();
    if tokens.is_empty() {
        None
    } else {
        Some(tokens.join(" "))
    }
}

pub fn resolve_under_root(path: &Path, root: &Path) -> Result<PathBuf, MemoryError> {
    if path
        .components()
        .any(|part| matches!(part, Component::ParentDir))
    {
        return Err(MemoryError::validation("path traversal reddedildi"));
    }
    let resolved = if path.is_absolute() {
        normalize(path)
    } else {
        normalize(
            &std::env::current_dir()
                .unwrap_or_else(|_| PathBuf::from("."))
                .join(path),
        )
    };
    let allowed = normalize(root);
    if resolved != allowed && !resolved.starts_with(&allowed) {
        return Err(MemoryError::validation("yol izin verilen kökün dışında"));
    }
    Ok(resolved)
}

fn normalize(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}

pub fn require_skill_lifecycle(value: &str) -> Result<SkillLifecycle, MemoryError> {
    SkillLifecycle::parse(value)
        .ok_or_else(|| MemoryError::validation("geçersiz skill yaşam döngüsü"))
}
