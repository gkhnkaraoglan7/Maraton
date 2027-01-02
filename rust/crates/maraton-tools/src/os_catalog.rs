use crate::gateway::ToolGateway;
use crate::handler::{CancellationSupport, HandlerContext, HandlerError, ToolHandler};
use crate::os_ops;
use crate::os_scope::ProjectScope;
use crate::terminal::{CommandRequest, TerminalRuntime, DEFAULT_OUTPUT_LIMIT};
use async_trait::async_trait;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;

pub fn install_os_catalog(gateway: &mut ToolGateway, project_root: &Path) -> Result<(), String> {
    let scope = ProjectScope::new(project_root)?;
    let runtime = Arc::new(Mutex::new(TerminalRuntime::new(scope.clone())));
    register_all(gateway)?;
    register_handlers(gateway, scope, Arc::clone(&runtime));
    gateway.set_os_runtime(runtime);
    enable_safe_tools(gateway)?;
    Ok(())
}

pub fn enable_tool(gateway: &mut ToolGateway, tool_id: &str) -> Result<(), String> {
    gateway
        .registry_mut()
        .enable_for_tests(tool_id)
        .map(|_| ())
        .map_err(|err| err.0)
}

fn register_all(gateway: &mut ToolGateway) -> Result<(), String> {
    let registry = gateway.registry_mut();
    let observe_out = observation_output();
    register(
        registry,
        "terminal.run",
        "Yapılandırılmış terminal gözlem komutu. kullanıcı adı için whoami kullan",
        terminal_input(),
        terminal_output(),
        vec!["observe".into()],
        "observation",
        8.0,
        "idempotent",
    )?;
    for (id, desc) in [
        ("fs.list_directory", "Proje dizinini listeler. Parametre: path"),
        ("fs.read_file", "Proje dosyasını sınırlı okur. path zorunlu; name değil. size, sha256, ends_with_newline döner"),
        ("fs.file_metadata", "Proje dosya bilgisini okur. path zorunlu; size, sha256, ends_with_newline döner"),
        ("fs.search_files", "Proje içinde dosya arar. Zorunlu parametre: query"),
        ("process.list", "Süreç listesini okur; kullanıcı adı vermez; truncated ise process.detail kullan"),
        ("process.detail", "Süreç ayrıntısını okur"),
        ("process.status", "Süreç durumunu okur"),
        ("process.resources", "Süreç kaynak kullanımını okur"),
        ("process.exists", "Süreç varlığını kontrol eder"),
        ("app.discover", "Kurulu uygulamaları keşfeder"),
        ("app.exists", "Uygulama varlığını kontrol eder"),
        ("app.info", "Uygulama ve paket bilgisini okur"),
        ("terminal.discover", "Allowlist executable keşfi"),
        ("package.inspect", "Paket kurulum durumunu okur"),
        ("dependency.inspect", "Bağımlılık durumunu okur"),
        ("package.preview", "Sistem paketi kurulumunu önizler. Proje dosyası yazmaz"),
        ("config.preview", "MARATON yapılandırma değişikliğini önizler. Proje dosyası için fs.write_file kullan",),
    ] {
        register(
            registry,
            id,
            desc,
            tool_input(id),
            observe_out.clone(),
            vec!["observe".into()],
            "observation",
            8.0,
            "idempotent",
        )?;
    }
    for (id, desc, risk, idem) in [
        (
            "fs.create_directory",
            "Proje dizini oluşturur",
            "project_change",
            "non_idempotent",
        ),
        (
            "fs.write_file",
            "Proje dosyası yazar. content tam dosya metnidir. Satır sonu gerekiyorsa content gerçek satır sonu karakteri içermelidir. Yazmadan önce preview=true zorunludur",
            "project_change",
            "non_idempotent",
        ),
        (
            "fs.move_file",
            "Proje dosyası taşır",
            "project_change",
            "non_idempotent",
        ),
        (
            "fs.copy_file",
            "Proje dosyası kopyalar",
            "project_change",
            "non_idempotent",
        ),
        (
            "fs.delete_file",
            "Proje dosyası siler",
            "destructive",
            "non_idempotent",
        ),
        (
            "process.kill",
            "Süreç sonlandırır",
            "host_control",
            "non_idempotent",
        ),
        (
            "service.change",
            "Servis durumunu değiştirir",
            "system_change",
            "non_idempotent",
        ),
        (
            "package.install",
            "Paket kurar",
            "system_change",
            "non_idempotent",
        ),
        (
            "package.remove",
            "Paket kaldırır",
            "system_change",
            "non_idempotent",
        ),
        (
            "config.apply",
            "Sistem yapılandırması uygular",
            "system_change",
            "non_idempotent",
        ),
    ] {
        register(
            registry,
            id,
            desc,
            tool_input(id),
            observe_out.clone(),
            vec!["project".into()],
            risk,
            8.0,
            idem,
        )?;
    }
    Ok(())
}

fn enable_safe_tools(gateway: &mut ToolGateway) -> Result<(), String> {
    for id in [
        "terminal.run",
        "terminal.discover",
        "fs.list_directory",
        "fs.read_file",
        "fs.file_metadata",
        "fs.search_files",
        "process.list",
        "process.detail",
        "process.status",
        "process.resources",
        "process.exists",
        "app.discover",
        "app.exists",
        "app.info",
        "package.inspect",
        "dependency.inspect",
    ] {
        enable_tool(gateway, id)?;
    }
    Ok(())
}

fn register_handlers(
    gateway: &mut ToolGateway,
    scope: ProjectScope,
    runtime: Arc<Mutex<TerminalRuntime>>,
) {
    gateway.register_handler(
        "terminal.run",
        Arc::new(TerminalRunHandler {
            runtime: Arc::clone(&runtime),
        }),
    );
    gateway.register_handler(
        "terminal.discover",
        Arc::new(DiscoverHandler {
            runtime: Arc::clone(&runtime),
        }),
    );
    let fs = Arc::new(FsHandler {
        scope: scope.clone(),
    });
    for id in [
        "fs.list_directory",
        "fs.read_file",
        "fs.file_metadata",
        "fs.search_files",
        "fs.create_directory",
        "fs.write_file",
        "fs.move_file",
        "fs.copy_file",
        "fs.delete_file",
    ] {
        gateway.register_handler(id, fs.clone());
    }
    let process = Arc::new(ProcessHandler);
    for id in [
        "process.list",
        "process.detail",
        "process.status",
        "process.resources",
        "process.exists",
        "process.kill",
    ] {
        gateway.register_handler(id, process.clone());
    }
    let apps = Arc::new(AppHandler {
        runtime: Arc::clone(&runtime),
    });
    for id in ["app.discover", "app.exists", "app.info"] {
        gateway.register_handler(id, apps.clone());
    }
    let packages = Arc::new(PackageHandler);
    for id in [
        "package.inspect",
        "dependency.inspect",
        "package.preview",
        "config.preview",
        "package.install",
        "package.remove",
        "config.apply",
        "service.change",
    ] {
        gateway.register_handler(id, packages.clone());
    }
}

struct TerminalRunHandler {
    runtime: Arc<Mutex<TerminalRuntime>>,
}

#[async_trait]
impl ToolHandler for TerminalRunHandler {
    fn cancellation_support(&self) -> CancellationSupport {
        CancellationSupport::Cooperative
    }

    async fn run(&self, ctx: HandlerContext) -> Result<Value, HandlerError> {
        let mut request = parse_command(&ctx)?;
        request.operation_id = ctx.execution_id.clone();
        let runtime = self.runtime.lock().expect("runtime").clone();
        match runtime.run(request, &ctx.cancel).await {
            Ok(outcome) if outcome.cancelled => Err(HandlerError::Cancelled),
            Ok(outcome) if outcome.termination == "uncertain" => {
                Err(HandlerError::Uncertain("process sonlandırılamadı".into()))
            }
            Ok(outcome) if outcome.timed_out => Err(HandlerError::TimedOut),
            Ok(outcome) => Ok(outcome.to_json()),
            Err(reason) if reason == "cancelled" => Err(HandlerError::Cancelled),
            Err(reason) => Err(HandlerError::Failed(reason)),
        }
    }
}

struct DiscoverHandler {
    runtime: Arc<Mutex<TerminalRuntime>>,
}

#[async_trait]
impl ToolHandler for DiscoverHandler {
    fn cancellation_support(&self) -> CancellationSupport {
        CancellationSupport::Cooperative
    }

    async fn run(&self, ctx: HandlerContext) -> Result<Value, HandlerError> {
        let name = arg_str(&ctx.arguments, "name").unwrap_or_default();
        let runtime = self.runtime.lock().expect("runtime").clone();
        Ok(runtime.discover_executable(&name))
    }
}

struct FsHandler {
    scope: ProjectScope,
}

#[async_trait]
impl ToolHandler for FsHandler {
    fn cancellation_support(&self) -> CancellationSupport {
        CancellationSupport::Cooperative
    }

    async fn run(&self, ctx: HandlerContext) -> Result<Value, HandlerError> {
        if ctx.cancel.is_cancelled() {
            return Err(HandlerError::Cancelled);
        }
        let path = arg_str(&ctx.arguments, "path").unwrap_or_else(|| ".".into());
        let result = match ctx.tool_id.as_str() {
            "fs.list_directory" => os_ops::list_directory(&self.scope, &path),
            "fs.read_file" => {
                let Some(path) =
                    arg_str(&ctx.arguments, "path").filter(|value| !value.trim().is_empty())
                else {
                    return Err(HandlerError::Failed(
                        "path zorunludur; dosya adı path alanında verilmelidir".into(),
                    ));
                };
                let max = ctx
                    .arguments
                    .get("max_bytes")
                    .and_then(Value::as_u64)
                    .unwrap_or(DEFAULT_OUTPUT_LIMIT as u64) as usize;
                os_ops::read_file(&self.scope, &path, max).map_err(|err| {
                    if err == "not_a_file" {
                        "not_a_file: path bir dosya olmalıdır".into()
                    } else {
                        err
                    }
                })
            }
            "fs.file_metadata" => {
                let Some(path) =
                    arg_str(&ctx.arguments, "path").filter(|value| !value.trim().is_empty())
                else {
                    return Err(HandlerError::Failed("path zorunludur".into()));
                };
                os_ops::file_metadata(&self.scope, &path)
            }
            "fs.search_files" => {
                let query = arg_str(&ctx.arguments, "query").unwrap_or_default();
                os_ops::search_files(&self.scope, &query, 50)
            }
            "fs.write_file" => {
                let content = arg_str(&ctx.arguments, "content").unwrap_or_default();
                let preview = ctx
                    .arguments
                    .get("preview")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                if preview {
                    os_ops::preview_write(&self.scope, &path, &content)
                } else {
                    os_ops::write_file(&self.scope, &path, &content)
                }
            }
            "fs.create_directory" => {
                if preview_flag(&ctx.arguments) {
                    os_ops::preview_create_directory(&self.scope, &path)
                } else {
                    os_ops::create_directory(&self.scope, &path)
                }
            }
            "fs.copy_file" => {
                let to = arg_str(&ctx.arguments, "to").unwrap_or_default();
                if preview_flag(&ctx.arguments) {
                    os_ops::preview_copy_file(&self.scope, &path, &to)
                } else {
                    os_ops::copy_file(&self.scope, &path, &to)
                }
            }
            "fs.move_file" => {
                let to = arg_str(&ctx.arguments, "to").unwrap_or_default();
                if preview_flag(&ctx.arguments) {
                    os_ops::preview_move_file(&self.scope, &path, &to)
                } else {
                    os_ops::move_file(&self.scope, &path, &to)
                }
            }
            "fs.delete_file" => {
                if preview_flag(&ctx.arguments) {
                    os_ops::preview_delete_file(&self.scope, &path)
                } else {
                    os_ops::delete_file(&self.scope, &path)
                }
            }
            _ => Err("unknown_fs_tool".into()),
        };
        result.map_err(HandlerError::Failed)
    }
}

struct ProcessHandler;

#[async_trait]
impl ToolHandler for ProcessHandler {
    fn cancellation_support(&self) -> CancellationSupport {
        CancellationSupport::Cooperative
    }

    async fn run(&self, ctx: HandlerContext) -> Result<Value, HandlerError> {
        if ctx.tool_id == "process.kill" {
            return Err(HandlerError::Failed("process_kill_disabled".into()));
        }
        let pid = ctx
            .arguments
            .get("pid")
            .and_then(Value::as_i64)
            .unwrap_or(0);
        let result = match ctx.tool_id.as_str() {
            "process.list" => Ok(os_ops::process_list()),
            "process.detail" => os_ops::process_detail(pid),
            "process.status" => os_ops::process_status(pid),
            "process.resources" => os_ops::process_resources(pid),
            "process.exists" => Ok(os_ops::process_exists(pid)),
            _ => Err("unknown_process_tool".into()),
        };
        result.map_err(HandlerError::Failed)
    }
}

struct AppHandler {
    runtime: Arc<Mutex<TerminalRuntime>>,
}

#[async_trait]
impl ToolHandler for AppHandler {
    fn cancellation_support(&self) -> CancellationSupport {
        CancellationSupport::Cooperative
    }

    async fn run(&self, ctx: HandlerContext) -> Result<Value, HandlerError> {
        let runtime = self.runtime.lock().expect("runtime").clone();
        let name = arg_str(&ctx.arguments, "name");
        Ok(match ctx.tool_id.as_str() {
            "app.discover" => os_ops::discover_apps(&runtime, name.as_deref()),
            "app.exists" => os_ops::app_exists(&runtime, &name.unwrap_or_default()),
            _ => os_ops::app_info(&runtime, &name.unwrap_or_default()),
        })
    }
}

struct PackageHandler;

#[async_trait]
impl ToolHandler for PackageHandler {
    fn cancellation_support(&self) -> CancellationSupport {
        CancellationSupport::Cooperative
    }

    async fn run(&self, ctx: HandlerContext) -> Result<Value, HandlerError> {
        let name = arg_str(&ctx.arguments, "name").unwrap_or_default();
        match ctx.tool_id.as_str() {
            "package.inspect" | "dependency.inspect" => Ok(os_ops::package_inspect(&name)),
            "package.preview" => Ok(os_ops::package_preview(&name)),
            "config.preview" => Ok(os_ops::config_preview(&name)),
            _ => Err(HandlerError::Failed("system_change_disabled".into())),
        }
    }
}

fn parse_command(ctx: &HandlerContext) -> Result<CommandRequest, HandlerError> {
    let executable = arg_str(&ctx.arguments, "executable")
        .ok_or_else(|| HandlerError::Failed("executable_required".into()))?;
    let argv = ctx
        .arguments
        .get("argv")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(Value::as_str)
                .map(ToOwned::to_owned)
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    let mut environment = HashMap::new();
    if let Some(map) = ctx.arguments.get("environment").and_then(Value::as_object) {
        for (key, value) in map {
            if let Some(text) = value.as_str() {
                environment.insert(key.clone(), text.to_string());
            }
        }
    }
    let timeout_ms = ctx
        .arguments
        .get("timeout_ms")
        .and_then(Value::as_u64)
        .unwrap_or(5_000);
    let output_limit = ctx
        .arguments
        .get("output_limit")
        .and_then(Value::as_u64)
        .unwrap_or(DEFAULT_OUTPUT_LIMIT as u64) as usize;
    Ok(CommandRequest {
        executable,
        argv,
        working_directory: arg_str(&ctx.arguments, "working_directory"),
        environment,
        timeout: Duration::from_millis(timeout_ms.max(1)),
        output_limit,
        operation_id: arg_str(&ctx.arguments, "operation_id")
            .unwrap_or_else(|| ctx.execution_id.clone()),
    })
}

fn preview_flag(arguments: &Value) -> bool {
    arguments
        .get("preview")
        .and_then(Value::as_bool)
        .unwrap_or(false)
}

fn arg_str(arguments: &Value, key: &str) -> Option<String> {
    arguments
        .get(key)
        .and_then(Value::as_str)
        .map(ToOwned::to_owned)
}

#[allow(clippy::too_many_arguments)]
fn register(
    registry: &mut crate::registry::ToolRegistry,
    tool_id: &str,
    description: &str,
    input: Value,
    output: Value,
    permissions: Vec<String>,
    risk: &str,
    timeout: f64,
    idempotency: &str,
) -> Result<(), String> {
    registry
        .register(
            tool_id,
            tool_id,
            description,
            input,
            output,
            permissions,
            risk,
            timeout,
            "none",
            idempotency,
            false,
        )
        .map(|_| ())
        .map_err(|err| err.0)
}

fn terminal_input() -> Value {
    json!({
        "type": "object",
        "properties": {
            "executable": {"type": "string", "minLength": 1},
            "argv": {"type": "array", "items": {"type": "string"}},
            "working_directory": {"type": "string"},
            "environment": {"type": "object"},
            "timeout_ms": {"type": "integer", "minimum": 1, "maximum": 7000},
            "output_limit": {"type": "integer", "minimum": 1, "maximum": 262144},
            "operation_id": {"type": "string"}
        },
        "required": ["executable"],
        "additionalProperties": false
    })
}

fn tool_input(tool_id: &str) -> Value {
    match tool_id {
        "fs.list_directory" => json!({
            "type": "object",
            "properties": {"path": {"type": "string"}},
            "additionalProperties": false
        }),
        "fs.read_file" => json!({
            "type": "object",
            "properties": {
                "path": {"type": "string", "minLength": 1},
                "max_bytes": {"type": "integer", "minimum": 1}
            },
            "required": ["path"],
            "additionalProperties": false
        }),
        "fs.file_metadata" => json!({
            "type": "object",
            "properties": {"path": {"type": "string", "minLength": 1}},
            "required": ["path"],
            "additionalProperties": false
        }),
        "fs.create_directory" | "fs.delete_file" => json!({
            "type": "object",
            "properties": {
                "path": {"type": "string", "minLength": 1},
                "preview": {"type": "boolean"}
            },
            "required": ["path"],
            "additionalProperties": false
        }),
        "fs.search_files" => json!({
            "type": "object",
            "properties": {"query": {"type": "string", "minLength": 1}},
            "required": ["query"],
            "additionalProperties": false
        }),
        "fs.write_file" => json!({
            "type": "object",
            "properties": {
                "path": {"type": "string", "minLength": 1},
                "content": {"type": "string", "description": "Dosyanın tam metni. Hedef satır sonu istiyorsa değer gerçek satır sonu karakteri ile biter"},
                "preview": {"type": "boolean"}
            },
            "required": ["path", "content"],
            "additionalProperties": false
        }),
        "fs.move_file" | "fs.copy_file" => json!({
            "type": "object",
            "properties": {
                "path": {"type": "string", "minLength": 1},
                "to": {"type": "string", "minLength": 1},
                "preview": {"type": "boolean"}
            },
            "required": ["path", "to"],
            "additionalProperties": false
        }),
        "process.list" => json!({
            "type": "object",
            "properties": {},
            "additionalProperties": false
        }),
        "process.detail" | "process.status" | "process.resources" | "process.exists"
        | "process.kill" => json!({
            "type": "object",
            "properties": {"pid": {"type": "integer"}},
            "required": ["pid"],
            "additionalProperties": false
        }),
        "app.discover" | "app.exists" | "app.info" | "terminal.discover" | "package.inspect"
        | "dependency.inspect" | "package.preview" | "package.install" | "package.remove" => {
            json!({
                "type": "object",
                "properties": {"name": {"type": "string"}},
                "additionalProperties": false
            })
        }
        "config.preview" => json!({
            "type": "object",
            "properties": {
                "name": {"type": "string", "minLength": 1}
            },
            "required": ["name"],
            "additionalProperties": false
        }),
        "config.apply" | "service.change" => json!({
            "type": "object",
            "properties": {
                "name": {"type": "string"},
                "path": {"type": "string"}
            },
            "additionalProperties": false
        }),
        _ => json!({
            "type": "object",
            "properties": {},
            "additionalProperties": false
        }),
    }
}

fn terminal_output() -> Value {
    json!({
        "type": "object",
        "properties": {
            "ok": {"type": "boolean"},
            "executable": {"type": "string"},
            "resolved_path": {},
            "argv": {"type": "array", "items": {"type": "string"}},
            "exit_code": {"type": "integer"},
            "stdout": {"type": "string"},
            "stderr": {"type": "string"},
            "stdout_truncated": {"type": "boolean"},
            "stderr_truncated": {"type": "boolean"},
            "duration_ms": {"type": "integer"},
            "pid": {"type": "integer"},
            "error_category": {"type": "string"},
            "timed_out": {"type": "boolean"},
            "cancelled": {"type": "boolean"},
            "termination": {"type": "string"},
            "started_at": {"type": "string"},
            "finished_at": {"type": "string"}
        },
        "required": ["ok", "executable", "exit_code", "stdout", "stderr"],
        "additionalProperties": false
    })
}

fn observation_output() -> Value {
    json!({
        "type": "object",
        "additionalProperties": true
    })
}
