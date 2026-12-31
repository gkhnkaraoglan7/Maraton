use crate::os_scope::{looks_binary, redact_secrets, ProjectScope};
use crate::terminal::{TerminalRuntime, TRUSTED_BIN_DIRS};
use serde_json::{json, Value};
use std::fs;
use std::io::Read;
use std::path::Path;

const READ_LIMIT: usize = 64 * 1024;
const SEARCH_LIMIT: usize = 200;
const PROCESS_LIMIT: usize = 200;
const APP_LIMIT: usize = 100;

pub fn list_directory(scope: &ProjectScope, path: &str) -> Result<Value, String> {
    let resolved = scope.resolve_existing(path)?;
    if !resolved.is_dir() {
        return Err("not_a_directory".into());
    }
    let mut entries = Vec::new();
    let mut truncated = false;
    for entry in fs::read_dir(&resolved).map_err(|err| err.to_string())? {
        let entry = entry.map_err(|err| err.to_string())?;
        let meta = fs::symlink_metadata(entry.path()).map_err(|err| err.to_string())?;
        entries.push(json!({
            "name": entry.file_name().to_string_lossy(),
            "is_dir": meta.is_dir(),
            "is_symlink": meta.file_type().is_symlink(),
            "size": meta.len(),
        }));
        if entries.len() >= SEARCH_LIMIT {
            truncated = true;
            break;
        }
    }
    Ok(json!({"ok": true, "path": resolved, "entries": entries, "truncated": truncated}))
}

pub fn read_file(scope: &ProjectScope, path: &str, max_bytes: usize) -> Result<Value, String> {
    let resolved = scope.resolve_existing(path)?;
    if !resolved.is_file() {
        return Err("not_a_file".into());
    }
    let limit = max_bytes.clamp(1, READ_LIMIT);
    let mut file = fs::File::open(&resolved).map_err(|err| err.to_string())?;
    let mut bytes = vec![0u8; limit + 1];
    let read = file.read(&mut bytes).map_err(|err| err.to_string())?;
    bytes.truncate(read);
    if looks_binary(&bytes) {
        return Ok(json!({
            "ok": false,
            "path": resolved,
            "binary": true,
            "error_category": "binary_file",
            "content": "",
            "truncated": false,
        }));
    }
    let truncated = bytes.len() > limit;
    if truncated {
        bytes.truncate(limit);
    }
    let size = fs::metadata(&resolved)
        .map(|meta| meta.len())
        .unwrap_or(read as u64);
    let content = redact_secrets(&String::from_utf8_lossy(&bytes));
    Ok(json!({
        "ok": true,
        "path": resolved,
        "binary": false,
        "content": content,
        "truncated": truncated || size as usize > bytes.len(),
        "size": size,
    }))
}

pub fn file_metadata(scope: &ProjectScope, path: &str) -> Result<Value, String> {
    let resolved = scope.resolve_existing(path)?;
    let meta = fs::symlink_metadata(&resolved).map_err(|err| err.to_string())?;
    Ok(json!({
        "ok": true,
        "path": resolved,
        "is_dir": meta.is_dir(),
        "is_file": meta.is_file(),
        "size": meta.len(),
        "readonly": meta.permissions().readonly(),
    }))
}

pub fn search_files(scope: &ProjectScope, query: &str, limit: usize) -> Result<Value, String> {
    if query.trim().is_empty() {
        return Err("query_required".into());
    }
    let mut hits = Vec::new();
    walk(
        scope.root(),
        scope,
        query,
        limit.clamp(1, SEARCH_LIMIT),
        &mut hits,
    )?;
    Ok(
        json!({"ok": true, "query": query, "hits": hits, "truncated": hits.len() >= limit.clamp(1, SEARCH_LIMIT)}),
    )
}

fn walk(
    dir: &Path,
    scope: &ProjectScope,
    query: &str,
    limit: usize,
    hits: &mut Vec<Value>,
) -> Result<(), String> {
    if hits.len() >= limit {
        return Ok(());
    }
    for entry in fs::read_dir(dir).map_err(|err| err.to_string())? {
        if hits.len() >= limit {
            break;
        }
        let entry = entry.map_err(|err| err.to_string())?;
        let path = entry.path();
        let meta = fs::symlink_metadata(&path).map_err(|err| err.to_string())?;
        if meta.file_type().is_symlink() {
            let Some(text) = path.to_str() else {
                continue;
            };
            if scope.resolve_existing(text).is_err() {
                continue;
            }
        }
        let name = entry.file_name().to_string_lossy().to_string();
        if name.contains(query) {
            hits.push(json!({"path": path, "name": name}));
        }
        if meta.is_dir() && !meta.file_type().is_symlink() {
            walk(&path, scope, query, limit, hits)?;
        }
    }
    Ok(())
}

pub fn preview_write(scope: &ProjectScope, path: &str, content: &str) -> Result<Value, String> {
    if content.len() > READ_LIMIT {
        return Err("content_too_large".into());
    }
    let resolved = scope.resolve_for_write(path)?;
    let previous = if resolved.exists() {
        let mut file = fs::File::open(&resolved).map_err(|err| err.to_string())?;
        let mut bytes = vec![0u8; READ_LIMIT + 1];
        let read = file.read(&mut bytes).map_err(|err| err.to_string())?;
        bytes.truncate(read.min(READ_LIMIT));
        if looks_binary(&bytes) {
            return Err("binary_file".into());
        }
        String::from_utf8_lossy(&bytes).into_owned()
    } else {
        String::new()
    };
    Ok(json!({
        "ok": true,
        "preview": true,
        "path": resolved,
        "diff": simple_diff(&previous, content),
        "bytes": content.len(),
    }))
}

pub fn write_file(scope: &ProjectScope, path: &str, content: &str) -> Result<Value, String> {
    if content.len() > READ_LIMIT {
        return Err("content_too_large".into());
    }
    let resolved = scope.resolve_for_write(path)?;
    if let Some(parent) = resolved.parent() {
        fs::create_dir_all(parent).map_err(|err| err.to_string())?;
        let parent_text = parent.to_str().ok_or_else(|| "invalid_path".to_string())?;
        if parent == scope.root() {
            // proje kökü
        } else {
            scope.resolve_existing(parent_text)?;
        }
    }
    fs::write(&resolved, content).map_err(|err| err.to_string())?;
    let canonical = fs::canonicalize(&resolved).map_err(|err| err.to_string())?;
    if canonical != scope.root() && !canonical.starts_with(scope.root()) {
        let _ = fs::remove_file(&canonical);
        return Err("path_outside_project".into());
    }
    Ok(json!({"ok": true, "preview": false, "path": canonical, "bytes": content.len()}))
}

pub fn create_directory(scope: &ProjectScope, path: &str) -> Result<Value, String> {
    let resolved = scope.resolve_for_write(path)?;
    fs::create_dir_all(&resolved).map_err(|err| err.to_string())?;
    let canonical = fs::canonicalize(&resolved).map_err(|err| err.to_string())?;
    if canonical != scope.root() && !canonical.starts_with(scope.root()) {
        return Err("path_outside_project".into());
    }
    Ok(json!({"ok": true, "path": canonical}))
}

pub fn copy_file(scope: &ProjectScope, from: &str, to: &str) -> Result<Value, String> {
    let src = scope.resolve_existing(from)?;
    let dst = scope.resolve_for_write(to)?;
    fs::copy(&src, &dst).map_err(|err| err.to_string())?;
    Ok(json!({"ok": true, "from": src, "to": dst}))
}

pub fn move_file(scope: &ProjectScope, from: &str, to: &str) -> Result<Value, String> {
    let src = scope.resolve_existing(from)?;
    let dst = scope.resolve_for_write(to)?;
    fs::rename(&src, &dst).map_err(|err| err.to_string())?;
    Ok(json!({"ok": true, "from": src, "to": dst}))
}

pub fn delete_file(scope: &ProjectScope, path: &str) -> Result<Value, String> {
    let resolved = scope.resolve_existing(path)?;
    if resolved.is_dir() {
        fs::remove_dir(&resolved).map_err(|err| err.to_string())?;
    } else {
        fs::remove_file(&resolved).map_err(|err| err.to_string())?;
    }
    Ok(json!({"ok": true, "path": resolved}))
}

pub fn process_list() -> Value {
    let mut items = Vec::new();
    if let Ok(entries) = fs::read_dir("/proc") {
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().to_string();
            if name.chars().all(|ch| ch.is_ascii_digit()) {
                if let Some(detail) = process_detail_inner(&name) {
                    items.push(detail);
                }
            }
            if items.len() >= PROCESS_LIMIT {
                break;
            }
        }
    }
    json!({"ok": true, "processes": items, "truncated": items.len() >= PROCESS_LIMIT})
}

pub fn process_detail(pid: i64) -> Result<Value, String> {
    process_detail_inner(&pid.to_string()).ok_or_else(|| "process_not_found".into())
}

pub fn process_exists(pid: i64) -> Value {
    json!({"ok": true, "pid": pid, "exists": Path::new(&format!("/proc/{pid}")).exists()})
}

pub fn process_status(pid: i64) -> Result<Value, String> {
    let detail = process_detail(pid)?;
    Ok(json!({
        "ok": true,
        "pid": pid,
        "state": detail.get("state").cloned().unwrap_or(Value::Null),
        "name": detail.get("name").cloned().unwrap_or(Value::Null),
    }))
}

pub fn process_resources(pid: i64) -> Result<Value, String> {
    let statm =
        fs::read_to_string(format!("/proc/{pid}/statm")).map_err(|_| "process_not_found")?;
    let parts: Vec<&str> = statm.split_whitespace().collect();
    Ok(json!({
        "ok": true,
        "pid": pid,
        "size_pages": parts.first().and_then(|v| v.parse::<i64>().ok()).unwrap_or(0),
        "resident_pages": parts.get(1).and_then(|v| v.parse::<i64>().ok()).unwrap_or(0),
    }))
}

fn process_detail_inner(pid: &str) -> Option<Value> {
    let stat = fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    let comm_start = stat.find('(')?;
    let comm_end = stat.rfind(')')?;
    let name = &stat[comm_start + 1..comm_end];
    let rest: Vec<&str> = stat[comm_end + 2..].split_whitespace().collect();
    let state = rest.first().copied().unwrap_or("?");
    Some(json!({
        "pid": pid.parse::<i64>().unwrap_or(0),
        "name": name,
        "state": state,
    }))
}

pub fn discover_apps(runtime: &TerminalRuntime, query: Option<&str>) -> Value {
    let mut apps = Vec::new();
    for dir in TRUSTED_BIN_DIRS {
        if let Ok(entries) = fs::read_dir(dir) {
            for entry in entries.flatten() {
                let name = entry.file_name().to_string_lossy().to_string();
                if let Some(q) = query {
                    if !name.contains(q) {
                        continue;
                    }
                }
                apps.push(runtime.discover_executable(&name));
                if apps.len() >= APP_LIMIT {
                    break;
                }
            }
        }
        if apps.len() >= APP_LIMIT {
            break;
        }
    }
    json!({
        "ok": true,
        "executables": apps,
        "desktop_entries": discover_desktop_entries(query),
        "truncated": apps.len() >= APP_LIMIT,
    })
}

pub fn app_exists(runtime: &TerminalRuntime, name: &str) -> Value {
    let discovered = runtime.discover_executable(name);
    let desktop = discover_desktop_entries(Some(name));
    let exists = discovered
        .get("found")
        .and_then(Value::as_bool)
        .unwrap_or(false)
        || desktop.iter().any(|item| {
            item.get("name")
                .and_then(Value::as_str)
                .is_some_and(|value| value.contains(name))
                || item
                    .get("exec")
                    .and_then(Value::as_str)
                    .is_some_and(|value| value.contains(name))
        });
    json!({
        "ok": true,
        "name": name,
        "exists": exists,
        "detail": discovered,
        "desktop_entries": desktop,
    })
}

pub fn app_info(runtime: &TerminalRuntime, name: &str) -> Value {
    let discovered = runtime.discover_executable(name);
    let found = discovered
        .get("found")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    json!({
        "ok": found,
        "name": name,
        "found": found,
        "reason": if found { Value::Null } else { json!("application_not_found") },
        "detail": discovered,
        "package": package_owner(name),
        "desktop_entries": discover_desktop_entries(Some(name)),
    })
}

fn discover_desktop_entries(query: Option<&str>) -> Vec<Value> {
    let mut items = Vec::new();
    for dir in ["/usr/share/applications", "/usr/local/share/applications"] {
        if let Ok(entries) = fs::read_dir(dir) {
            for entry in entries.flatten() {
                let path = entry.path();
                if path.extension().and_then(|ext| ext.to_str()) != Some("desktop") {
                    continue;
                }
                let text = fs::read_to_string(&path).unwrap_or_default();
                let name = desktop_field(&text, "Name").unwrap_or_default();
                let exec = desktop_field(&text, "Exec").unwrap_or_default();
                if let Some(q) = query {
                    if !name.contains(q) && !exec.contains(q) {
                        continue;
                    }
                }
                items.push(json!({
                    "name": name,
                    "exec": exec,
                    "path": path,
                }));
                if items.len() >= 50 {
                    return items;
                }
            }
        }
    }
    items
}

fn desktop_field(text: &str, key: &str) -> Option<String> {
    text.lines()
        .find(|line| line.starts_with(&format!("{key}=")))
        .map(|line| line[key.len() + 1..].to_string())
}

fn package_owner(name: &str) -> Value {
    let path = format!("/usr/bin/{name}");
    let output = std::process::Command::new("/usr/bin/dpkg")
        .args(["-S", &path])
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .output();
    match output {
        Ok(out) if out.status.success() => {
            json!(String::from_utf8_lossy(&out.stdout).trim().to_string())
        }
        Ok(_) => json!("unknown"),
        Err(_) => json!("package_manager_unavailable"),
    }
}

pub fn package_inspect(name: &str) -> Value {
    if name.trim().is_empty() || name.contains('/') || name.contains("..") {
        return json!({"ok": false, "name": name, "installed": false, "reason": "invalid_package_name"});
    }
    let output = std::process::Command::new("/usr/bin/dpkg")
        .args(["-s", name])
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .output();
    match output {
        Ok(out) if out.status.success() => json!({
            "ok": true,
            "name": name,
            "installed": true,
            "detail": redact_secrets(&String::from_utf8_lossy(&out.stdout)),
        }),
        Ok(_) => json!({"ok": true, "name": name, "installed": false, "detail": ""}),
        Err(_) => {
            json!({"ok": false, "name": name, "installed": false, "reason": "package_manager_unavailable"})
        }
    }
}

pub fn package_preview(name: &str) -> Value {
    json!({
        "ok": true,
        "name": name,
        "action": "install_preview",
        "enabled": false,
        "reason": "package_install_disabled",
    })
}

pub fn config_preview(name: &str) -> Value {
    json!({
        "ok": true,
        "name": name,
        "action": "config_preview",
        "enabled": false,
        "reason": "system_configuration_disabled",
    })
}

fn simple_diff(before: &str, after: &str) -> String {
    if before == after {
        return "no changes".into();
    }
    format!("--- before\n+++ after\n-{before}\n+{after}")
}
