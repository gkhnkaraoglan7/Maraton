use crate::browser_runtime::BrowserRuntime;
use crate::gateway::ToolGateway;
use crate::handler::{CancellationSupport, HandlerContext, HandlerError, ToolHandler};
use crate::os_scope::ProjectScope;
use async_trait::async_trait;
use serde_json::{json, Value};
use std::path::Path;
use std::sync::Arc;
use tokio::sync::Mutex;

pub fn install_browser_catalog(
    gateway: &mut ToolGateway,
    project_root: &Path,
) -> Result<(), String> {
    let scope = ProjectScope::new(project_root)?;
    let runtime = Arc::new(Mutex::new(BrowserRuntime::new(project_root, scope)?));
    register_all(gateway)?;
    register_handlers(gateway, Arc::clone(&runtime));
    gateway.set_browser_runtime(runtime);
    enable_safe_tools(gateway)?;
    Ok(())
}

fn register_all(gateway: &mut ToolGateway) -> Result<(), String> {
    let registry = gateway.registry_mut();
    let observe_out = observation_output();
    let specs = [
        (
            "browser.status",
            "Browser runtime durumunu okur",
            8.0,
            "idempotent",
            empty_input(),
        ),
        (
            "browser.tabs",
            "Açık sekmeleri listeler",
            8.0,
            "non_idempotent",
            seq_input(),
        ),
        (
            "browser.get_page",
            "Sayfa özetini okur",
            8.0,
            "non_idempotent",
            seq_input(),
        ),
        (
            "browser.get_dom",
            "Sayfa DOM kaynağını okur",
            8.0,
            "non_idempotent",
            seq_input(),
        ),
        (
            "browser.get_accessibility_tree",
            "Sayfa erişilebilirlik ağacını okur",
            8.0,
            "non_idempotent",
            seq_input(),
        ),
        (
            "browser.get_visible_text",
            "Görünür sayfa metnini okur",
            8.0,
            "non_idempotent",
            seq_input(),
        ),
        (
            "browser.get_page_metadata",
            "Sayfa URL ve başlığını okur",
            8.0,
            "non_idempotent",
            seq_input(),
        ),
        (
            "browser.get_screenshot",
            "Sayfa ekran görüntüsünü kaydeder",
            10.0,
            "non_idempotent",
            seq_input(),
        ),
        (
            "browser.wait",
            "Sayfa koşulunu bekler",
            15.0,
            "non_idempotent",
            wait_input(),
        ),
        (
            "browser.launch",
            "İzole Firefox oturumu başlatır",
            45.0,
            "conditional",
            empty_input(),
        ),
        (
            "browser.close",
            "Firefox oturumunu kapatır",
            10.0,
            "conditional",
            empty_input(),
        ),
        (
            "browser.restart",
            "Firefox oturumunu yeniden başlatır",
            50.0,
            "conditional",
            empty_input(),
        ),
        (
            "browser.new_tab",
            "Yeni sekme açar",
            10.0,
            "non_idempotent",
            new_tab_input(),
        ),
        (
            "browser.switch_tab",
            "Sekme değiştirir",
            8.0,
            "conditional",
            handle_input(true),
        ),
        (
            "browser.close_tab",
            "Sekme kapatır",
            8.0,
            "non_idempotent",
            handle_input(false),
        ),
        (
            "browser.navigate",
            "İzinli URL'ye gider; her URL için çağır",
            15.0,
            "non_idempotent",
            url_input(),
        ),
        (
            "browser.back",
            "Tarayıcı geçmişinde geri gider",
            10.0,
            "non_idempotent",
            seq_input(),
        ),
        (
            "browser.forward",
            "Tarayıcı geçmişinde ileri gider",
            10.0,
            "non_idempotent",
            seq_input(),
        ),
        (
            "browser.reload",
            "Sayfayı yeniler",
            10.0,
            "non_idempotent",
            seq_input(),
        ),
        (
            "browser.scroll",
            "Sayfayı kaydırır",
            8.0,
            "non_idempotent",
            scroll_input(),
        ),
        (
            "browser.hover",
            "Öğenin üzerine gelir",
            8.0,
            "non_idempotent",
            selector_input(),
        ),
    ];
    for (id, desc, timeout, idem, input) in specs {
        register(
            registry,
            id,
            desc,
            input,
            observe_out.clone(),
            vec!["observe".into()],
            "observation",
            timeout,
            idem,
        )?;
    }
    let interaction = [
        (
            "browser.click",
            "Sayfa öğesine tıklar; form gönderebilir veya hesap durumunu değiştirebilir",
            8.0,
            "non_idempotent",
            selector_input(),
        ),
        (
            "browser.type",
            "Form alanına yazar; gönderim etkisi doğurabilir",
            8.0,
            "non_idempotent",
            type_input(),
        ),
        (
            "browser.select",
            "Seçim kutusundan seçer; form durumunu değiştirir",
            8.0,
            "non_idempotent",
            select_input(),
        ),
        (
            "browser.press_key",
            "Klavye tuşu gönderir; Enter form gönderebilir",
            8.0,
            "non_idempotent",
            key_input(),
        ),
        (
            "browser.fill_form",
            "Form alanlarını doldurur; göndermez ama sayfa durumunu değiştirir",
            10.0,
            "non_idempotent",
            fill_form_input(),
        ),
    ];
    for (id, desc, timeout, idem, input) in interaction {
        register(
            registry,
            id,
            desc,
            input,
            observe_out.clone(),
            vec!["observe".into()],
            "browser_interaction",
            timeout,
            idem,
        )?;
    }
    register(
        registry,
        "browser.upload_file",
        "Proje dosyasını forma yükler; çalıştırmaz",
        upload_input(),
        observe_out.clone(),
        vec!["project".into()],
        "external_effect",
        15.0,
        "non_idempotent",
    )?;
    register(
        registry,
        "browser.download_file",
        "İndirmeyi proje dizinine alır; çalıştırmaz",
        download_input(),
        observe_out,
        vec!["project".into()],
        "external_effect",
        15.0,
        "non_idempotent",
    )?;
    Ok(())
}

fn enable_safe_tools(gateway: &mut ToolGateway) -> Result<(), String> {
    for id in [
        "browser.status",
        "browser.launch",
        "browser.close",
        "browser.restart",
        "browser.tabs",
        "browser.new_tab",
        "browser.switch_tab",
        "browser.close_tab",
        "browser.navigate",
        "browser.back",
        "browser.forward",
        "browser.reload",
        "browser.wait",
        "browser.get_page",
        "browser.get_dom",
        "browser.get_accessibility_tree",
        "browser.get_visible_text",
        "browser.get_page_metadata",
        "browser.get_screenshot",
        "browser.click",
        "browser.type",
        "browser.select",
        "browser.scroll",
        "browser.press_key",
        "browser.hover",
        "browser.fill_form",
    ] {
        crate::os_catalog::enable_tool(gateway, id)?;
    }
    Ok(())
}

fn register_handlers(gateway: &mut ToolGateway, runtime: Arc<Mutex<BrowserRuntime>>) {
    let handler = Arc::new(BrowserHandler { runtime });
    for id in [
        "browser.status",
        "browser.launch",
        "browser.close",
        "browser.restart",
        "browser.tabs",
        "browser.new_tab",
        "browser.switch_tab",
        "browser.close_tab",
        "browser.navigate",
        "browser.back",
        "browser.forward",
        "browser.reload",
        "browser.wait",
        "browser.get_page",
        "browser.get_dom",
        "browser.get_accessibility_tree",
        "browser.get_visible_text",
        "browser.get_page_metadata",
        "browser.get_screenshot",
        "browser.click",
        "browser.type",
        "browser.select",
        "browser.scroll",
        "browser.press_key",
        "browser.hover",
        "browser.fill_form",
        "browser.upload_file",
        "browser.download_file",
    ] {
        gateway.register_handler(id, handler.clone());
    }
}

struct BrowserHandler {
    runtime: Arc<Mutex<BrowserRuntime>>,
}

#[async_trait]
impl ToolHandler for BrowserHandler {
    fn cancellation_support(&self) -> CancellationSupport {
        CancellationSupport::Cooperative
    }

    async fn run(&self, ctx: HandlerContext) -> Result<Value, HandlerError> {
        if ctx.cancel.is_cancelled() {
            return Err(HandlerError::Cancelled);
        }
        let mut runtime = self.runtime.lock().await;
        match runtime
            .dispatch(&ctx.tool_id, &ctx.arguments, &ctx.cancel)
            .await
        {
            Ok(value) => {
                if crate::browser_receipt::is_browser_observation_tool(&ctx.tool_id) {
                    runtime
                        .capture_observation(&ctx.execution_id, &ctx.tool_id, &value, &ctx.cancel)
                        .await
                        .map_err(HandlerError::Failed)?;
                }
                Ok(value)
            }
            Err(reason) if reason == "cancelled" => Err(HandlerError::Cancelled),
            Err(reason) if reason == "timeout" || reason == "download_timeout" => {
                Err(HandlerError::TimedOut)
            }
            Err(reason) => Err(HandlerError::Failed(reason)),
        }
    }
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

fn seq_prop() -> Value {
    json!({"type": "integer", "minimum": 1})
}

fn empty_input() -> Value {
    json!({
        "type": "object",
        "properties": {},
        "additionalProperties": false
    })
}

fn seq_input() -> Value {
    json!({
        "type": "object",
        "properties": {"seq": seq_prop()},
        "additionalProperties": false
    })
}

fn url_input() -> Value {
    json!({
        "type": "object",
        "properties": {
            "url": {"type": "string", "minLength": 1},
            "seq": seq_prop()
        },
        "required": ["url"],
        "additionalProperties": false
    })
}

fn new_tab_input() -> Value {
    json!({
        "type": "object",
        "properties": {
            "url": {"type": "string", "minLength": 1},
            "seq": seq_prop()
        },
        "additionalProperties": false
    })
}

fn handle_input(required: bool) -> Value {
    let mut schema = json!({
        "type": "object",
        "properties": {
            "handle": {"type": "string", "minLength": 1},
            "seq": seq_prop()
        },
        "additionalProperties": false
    });
    if required {
        schema["required"] = json!(["handle"]);
    }
    schema
}

fn selector_input() -> Value {
    json!({
        "type": "object",
        "properties": {
            "selector": {"type": "string", "minLength": 1},
            "seq": seq_prop()
        },
        "required": ["selector"],
        "additionalProperties": false
    })
}

fn type_input() -> Value {
    json!({
        "type": "object",
        "properties": {
            "selector": {"type": "string", "minLength": 1},
            "text": {"type": "string"},
            "clear": {"type": "boolean"},
            "seq": seq_prop()
        },
        "required": ["selector", "text"],
        "additionalProperties": false
    })
}

fn select_input() -> Value {
    json!({
        "type": "object",
        "properties": {
            "selector": {"type": "string", "minLength": 1},
            "value": {"type": "string"},
            "label": {"type": "string"},
            "seq": seq_prop()
        },
        "required": ["selector"],
        "additionalProperties": false
    })
}

fn scroll_input() -> Value {
    json!({
        "type": "object",
        "properties": {
            "selector": {"type": "string", "minLength": 1},
            "x": {"type": "integer"},
            "y": {"type": "integer"},
            "seq": seq_prop()
        },
        "additionalProperties": false
    })
}

fn key_input() -> Value {
    json!({
        "type": "object",
        "properties": {
            "key": {"type": "string", "minLength": 1},
            "seq": seq_prop()
        },
        "required": ["key"],
        "additionalProperties": false
    })
}

fn wait_input() -> Value {
    json!({
        "type": "object",
        "properties": {
            "selector": {"type": "string", "minLength": 1},
            "text": {"type": "string"},
            "url_contains": {"type": "string"},
            "timeout_ms": {"type": "integer", "minimum": 1, "maximum": 14000},
            "seq": seq_prop()
        },
        "additionalProperties": false
    })
}

fn fill_form_input() -> Value {
    json!({
        "type": "object",
        "properties": {
            "fields": {
                "type": "array",
                "items": {
                    "type": "object",
                    "properties": {
                        "selector": {"type": "string", "minLength": 1},
                        "text": {"type": "string"}
                    },
                    "required": ["selector", "text"],
                    "additionalProperties": false
                }
            },
            "seq": seq_prop()
        },
        "required": ["fields"],
        "additionalProperties": false
    })
}

fn upload_input() -> Value {
    json!({
        "type": "object",
        "properties": {
            "selector": {"type": "string", "minLength": 1},
            "path": {"type": "string", "minLength": 1},
            "seq": seq_prop()
        },
        "required": ["selector", "path"],
        "additionalProperties": false
    })
}

fn download_input() -> Value {
    json!({
        "type": "object",
        "properties": {
            "url": {"type": "string", "minLength": 1},
            "selector": {"type": "string", "minLength": 1},
            "filename": {"type": "string", "minLength": 1},
            "seq": seq_prop()
        },
        "additionalProperties": false
    })
}

fn observation_output() -> Value {
    json!({
        "type": "object",
        "properties": {
            "ok": {"type": "boolean"},
            "untrusted": {"type": "boolean"}
        },
        "required": ["ok"],
        "additionalProperties": true
    })
}
