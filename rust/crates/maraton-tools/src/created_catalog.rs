//! Model tarafından üretilen araçlar. Doğrulanmadan etkinleşmez.
//! Yalnızca mevcut gözlem araçlarını sarar; Policy ve proje kapsamı korunur.

use crate::gateway::ToolGateway;
use crate::handler::{CancellationSupport, HandlerContext, HandlerError, ToolHandler};
use crate::os_ops;
use crate::os_scope::ProjectScope;
use crate::terminal::DEFAULT_OUTPUT_LIMIT;
use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

const ALLOWED_INNER: &[&str] = &[
    "fs.read_file",
    "fs.list_directory",
    "fs.file_metadata",
    "fs.search_files",
];

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CreatedToolRecord {
    pub tool_id: String,
    pub description: String,
    pub inner_tool: String,
    pub default_arguments: Value,
    pub lifecycle: String,
    pub test_evidence: Option<String>,
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct CreatedToolStore {
    tools: Vec<CreatedToolRecord>,
}

#[derive(Clone)]
pub struct CreatedToolHub {
    path: PathBuf,
    inner: Arc<Mutex<CreatedToolStore>>,
}

impl CreatedToolHub {
    pub fn open(memory_root: &Path) -> Result<Self, String> {
        let index = memory_root.join("index");
        fs::create_dir_all(&index).map_err(|err| err.to_string())?;
        let path = index.join("created_tools.json");
        let store = if path.is_file() {
            let text = fs::read_to_string(&path).map_err(|err| err.to_string())?;
            serde_json::from_str(&text).unwrap_or_default()
        } else {
            CreatedToolStore::default()
        };
        Ok(Self {
            path,
            inner: Arc::new(Mutex::new(store)),
        })
    }

    fn persist(&self, store: &CreatedToolStore) -> Result<(), String> {
        let text = serde_json::to_string_pretty(store).map_err(|err| err.to_string())?;
        fs::write(&self.path, text).map_err(|err| err.to_string())
    }

    pub fn list(&self) -> Vec<CreatedToolRecord> {
        self.inner.lock().expect("created tool store").tools.clone()
    }

    pub fn get(&self, tool_id: &str) -> Option<CreatedToolRecord> {
        self.list().into_iter().find(|item| item.tool_id == tool_id)
    }

    pub fn draft(
        &self,
        tool_id: &str,
        description: &str,
        inner_tool: &str,
        default_arguments: Value,
    ) -> Result<CreatedToolRecord, String> {
        validate_created_id(tool_id)?;
        if !ALLOWED_INNER.contains(&inner_tool) {
            return Err("created araç yalnızca gözlem araçlarını sarabilir".into());
        }
        if description.trim().is_empty() {
            return Err("description boş olamaz".into());
        }
        if !default_arguments.is_object() {
            return Err("default_arguments nesne olmalıdır".into());
        }
        let mut store = self.inner.lock().expect("created tool store");
        if store.tools.iter().any(|item| item.tool_id == tool_id) {
            return Err("tool_id zaten kayıtlı".into());
        }
        let record = CreatedToolRecord {
            tool_id: tool_id.to_string(),
            description: description.to_string(),
            inner_tool: inner_tool.to_string(),
            default_arguments,
            lifecycle: "candidate".into(),
            test_evidence: None,
        };
        store.tools.push(record.clone());
        self.persist(&store)?;
        Ok(record)
    }

    pub fn mark_verified(
        &self,
        tool_id: &str,
        evidence: &str,
    ) -> Result<CreatedToolRecord, String> {
        let mut store = self.inner.lock().expect("created tool store");
        let record = store
            .tools
            .iter_mut()
            .find(|item| item.tool_id == tool_id)
            .ok_or_else(|| "created araç yok".to_string())?;
        if record.lifecycle != "candidate" && record.lifecycle != "testing" {
            return Err("yalnızca aday araç test edilebilir".into());
        }
        record.lifecycle = "verified".into();
        record.test_evidence = Some(evidence.to_string());
        let cloned = record.clone();
        self.persist(&store)?;
        Ok(cloned)
    }

    pub fn activate(&self, tool_id: &str) -> Result<CreatedToolRecord, String> {
        let mut store = self.inner.lock().expect("created tool store");
        let record = store
            .tools
            .iter_mut()
            .find(|item| item.tool_id == tool_id)
            .ok_or_else(|| "created araç yok".to_string())?;
        if record.lifecycle == "active" {
            return Ok(record.clone());
        }
        if record.lifecycle != "verified" {
            return Err("test edilmemiş araç active olamaz".into());
        }
        record.lifecycle = "active".into();
        let cloned = record.clone();
        self.persist(&store)?;
        Ok(cloned)
    }
}

pub fn install_creator_tools(
    gateway: &mut ToolGateway,
    project_root: &Path,
    hub: Arc<CreatedToolHub>,
) -> Result<(), String> {
    let scope = ProjectScope::new(project_root)?;
    register_creator_tool(
        gateway,
        "tool.draft",
        "Yeni gözlem aracını aday olarak kaydeder. Yazma, terminal veya host_control sarılamaz. Etkinleşmez.",
        json!({
            "type": "object",
            "properties": {
                "tool_id": {"type": "string", "minLength": 1},
                "description": {"type": "string", "minLength": 1},
                "inner_tool": {"type": "string", "minLength": 1},
                "default_arguments": {"type": "object"}
            },
            "required": ["tool_id", "description", "inner_tool", "default_arguments"],
            "additionalProperties": false
        }),
        "non_idempotent",
    )?;
    gateway.register_handler(
        "tool.draft",
        Arc::new(DraftHandler {
            hub: Arc::clone(&hub),
        }),
    );

    register_creator_tool(
        gateway,
        "tool.test",
        "Aday created aracı izole çalıştırır. Başarılı test verified yapar; active etmez.",
        json!({
            "type": "object",
            "properties": {
                "tool_id": {"type": "string", "minLength": 1}
            },
            "required": ["tool_id"],
            "additionalProperties": false
        }),
        "conditional",
    )?;
    gateway.register_handler(
        "tool.test",
        Arc::new(TestHandler {
            hub: Arc::clone(&hub),
            scope: scope.clone(),
        }),
    );

    register_creator_tool(
        gateway,
        "tool.activate",
        "Doğrulanmış created aracı etkinleştirir. Testsiz araç active olamaz. Policy değişmez.",
        json!({
            "type": "object",
            "properties": {
                "tool_id": {"type": "string", "minLength": 1}
            },
            "required": ["tool_id"],
            "additionalProperties": false
        }),
        "conditional",
    )?;
    gateway.register_handler(
        "tool.activate",
        Arc::new(ActivateHandler {
            hub: Arc::clone(&hub),
        }),
    );

    register_creator_tool(
        gateway,
        "tool.list",
        "Created araçları listeler. içeriği vermez; çağır.",
        json!({
            "type": "object",
            "properties": {},
            "additionalProperties": false
        }),
        "idempotent",
    )?;
    gateway.register_handler(
        "tool.list",
        Arc::new(ListHandler {
            hub: Arc::clone(&hub),
        }),
    );

    load_active_created_tools(gateway, &scope, &hub)
}

pub fn load_active_created_tools(
    gateway: &mut ToolGateway,
    scope: &ProjectScope,
    hub: &CreatedToolHub,
) -> Result<(), String> {
    for record in hub.list() {
        if record.lifecycle != "active" {
            continue;
        }
        register_created_tool(gateway, scope, &record)?;
    }
    Ok(())
}

fn register_created_tool(
    gateway: &mut ToolGateway,
    scope: &ProjectScope,
    record: &CreatedToolRecord,
) -> Result<(), String> {
    if gateway.registry().find(&record.tool_id).is_some() {
        crate::os_catalog::enable_tool(gateway, &record.tool_id)?;
        return Ok(());
    }
    gateway.register_tool(
        &record.tool_id,
        &record.tool_id,
        &record.description,
        json!({
            "type": "object",
            "properties": {},
            "additionalProperties": true
        }),
        json!({
            "type": "object",
            "additionalProperties": true
        }),
        vec!["observe".into()],
        "observation",
        5.0,
        "none",
        "idempotent",
        true,
    )?;
    gateway.register_handler(
        &record.tool_id,
        Arc::new(CreatedInvokeHandler {
            record: record.clone(),
            scope: scope.clone(),
        }),
    );
    Ok(())
}

fn register_creator_tool(
    gateway: &mut ToolGateway,
    tool_id: &str,
    description: &str,
    input: Value,
    idempotency: &str,
) -> Result<(), String> {
    gateway.register_tool(
        tool_id,
        tool_id,
        description,
        input,
        json!({
            "type": "object",
            "additionalProperties": true
        }),
        vec!["observe".into()],
        "observation",
        5.0,
        "none",
        idempotency,
        true,
    )?;
    Ok(())
}

fn validate_created_id(tool_id: &str) -> Result<(), String> {
    let Some(rest) = tool_id.strip_prefix("created.") else {
        return Err("tool_id created. ile başlamalıdır".into());
    };
    if rest.len() < 2
        || rest.len() > 41
        || !rest
            .chars()
            .all(|ch| ch.is_ascii_lowercase() || ch.is_ascii_digit() || ch == '_')
        || !rest
            .chars()
            .next()
            .is_some_and(|ch| ch.is_ascii_lowercase())
    {
        return Err("tool_id created.küçük_ad biçiminde olmalıdır".into());
    }
    Ok(())
}

fn run_inner(scope: &ProjectScope, inner_tool: &str, arguments: &Value) -> Result<Value, String> {
    match inner_tool {
        "fs.read_file" => {
            let path = arguments
                .get("path")
                .and_then(Value::as_str)
                .filter(|value| !value.trim().is_empty())
                .ok_or_else(|| "path zorunludur".to_string())?;
            os_ops::read_file(scope, path, DEFAULT_OUTPUT_LIMIT)
        }
        "fs.list_directory" => {
            let path = arguments.get("path").and_then(Value::as_str).unwrap_or(".");
            os_ops::list_directory(scope, path)
        }
        "fs.file_metadata" => {
            let path = arguments
                .get("path")
                .and_then(Value::as_str)
                .filter(|value| !value.trim().is_empty())
                .ok_or_else(|| "path zorunludur".to_string())?;
            os_ops::file_metadata(scope, path)
        }
        "fs.search_files" => {
            let query = arguments
                .get("query")
                .and_then(Value::as_str)
                .filter(|value| !value.trim().is_empty())
                .ok_or_else(|| "query zorunludur".to_string())?;
            os_ops::search_files(scope, query, 50)
        }
        _ => Err("iç araç izinli değil".into()),
    }
}

fn merge_arguments(defaults: &Value, overlay: &Value) -> Value {
    let mut merged = defaults.as_object().cloned().unwrap_or_default();
    if let Some(map) = overlay.as_object() {
        for (key, value) in map {
            merged.insert(key.clone(), value.clone());
        }
    }
    Value::Object(merged)
}

struct DraftHandler {
    hub: Arc<CreatedToolHub>,
}

#[async_trait]
impl ToolHandler for DraftHandler {
    fn cancellation_support(&self) -> CancellationSupport {
        CancellationSupport::Uncancellable
    }

    async fn run(&self, context: HandlerContext) -> Result<Value, HandlerError> {
        let tool_id = required_str(&context.arguments, "tool_id")?;
        let description = required_str(&context.arguments, "description")?;
        let inner_tool = required_str(&context.arguments, "inner_tool")?;
        let defaults = context
            .arguments
            .get("default_arguments")
            .cloned()
            .unwrap_or_else(|| json!({}));
        let record = self
            .hub
            .draft(tool_id, description, inner_tool, defaults)
            .map_err(HandlerError::Failed)?;
        Ok(record_json(&record))
    }
}

struct TestHandler {
    hub: Arc<CreatedToolHub>,
    scope: ProjectScope,
}

#[async_trait]
impl ToolHandler for TestHandler {
    fn cancellation_support(&self) -> CancellationSupport {
        CancellationSupport::Cooperative
    }

    async fn run(&self, context: HandlerContext) -> Result<Value, HandlerError> {
        let tool_id = required_str(&context.arguments, "tool_id")?;
        let record = self
            .hub
            .get(tool_id)
            .ok_or_else(|| HandlerError::Failed("created araç yok".into()))?;
        let output = run_inner(&self.scope, &record.inner_tool, &record.default_arguments)
            .map_err(HandlerError::Failed)?;
        let evidence = format!(
            "inner={} ok={}",
            record.inner_tool,
            output.get("ok").and_then(Value::as_bool).unwrap_or(true)
        );
        if output.get("ok") == Some(&Value::Bool(false)) {
            return Err(HandlerError::Failed("created araç testi başarısız".into()));
        }
        let verified = self
            .hub
            .mark_verified(tool_id, &evidence)
            .map_err(HandlerError::Failed)?;
        Ok(json!({
            "lifecycle": verified.lifecycle,
            "tool_id": verified.tool_id,
            "test_evidence": verified.test_evidence,
            "output": output
        }))
    }
}

struct ActivateHandler {
    hub: Arc<CreatedToolHub>,
}

#[async_trait]
impl ToolHandler for ActivateHandler {
    fn cancellation_support(&self) -> CancellationSupport {
        CancellationSupport::Uncancellable
    }

    async fn run(&self, context: HandlerContext) -> Result<Value, HandlerError> {
        let tool_id = required_str(&context.arguments, "tool_id")?;
        let record = self.hub.activate(tool_id).map_err(HandlerError::Failed)?;
        Ok(record_json(&record))
    }
}

struct ListHandler {
    hub: Arc<CreatedToolHub>,
}

#[async_trait]
impl ToolHandler for ListHandler {
    fn cancellation_support(&self) -> CancellationSupport {
        CancellationSupport::Uncancellable
    }

    async fn run(&self, _context: HandlerContext) -> Result<Value, HandlerError> {
        Ok(json!({
            "tools": self.hub.list().iter().map(record_json).collect::<Vec<_>>(),
            "note": "tool.list dosya içeriği vermez; içerik için active created aracı çağır"
        }))
    }
}

struct CreatedInvokeHandler {
    record: CreatedToolRecord,
    scope: ProjectScope,
}

#[async_trait]
impl ToolHandler for CreatedInvokeHandler {
    fn cancellation_support(&self) -> CancellationSupport {
        CancellationSupport::Cooperative
    }

    async fn run(&self, context: HandlerContext) -> Result<Value, HandlerError> {
        let arguments = merge_arguments(&self.record.default_arguments, &context.arguments);
        run_inner(&self.scope, &self.record.inner_tool, &arguments).map_err(HandlerError::Failed)
    }
}

fn record_json(record: &CreatedToolRecord) -> Value {
    json!({
        "tool_id": record.tool_id,
        "description": record.description,
        "inner_tool": record.inner_tool,
        "default_arguments": record.default_arguments,
        "lifecycle": record.lifecycle,
        "test_evidence": record.test_evidence
    })
}

fn required_str<'a>(arguments: &'a Value, key: &str) -> Result<&'a str, HandlerError> {
    arguments
        .get(key)
        .and_then(Value::as_str)
        .filter(|value| !value.trim().is_empty())
        .ok_or_else(|| HandlerError::Failed(format!("{key} zorunludur")))
}
