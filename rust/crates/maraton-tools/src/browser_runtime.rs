use crate::browser_policy::{validate_current_url, validate_navigation_url, UrlPolicy};
use crate::browser_receipt::{
    hash_session_id, is_browser_observation_tool, sha256_hex, BrowserObservation,
    BROWSER_CONTENT_LIMIT,
};
use crate::cancel::ExecutionCancel;
use crate::os_scope::{redact_secrets, ProjectScope};
use chrono::{SecondsFormat, Utc};
use reqwest::Client;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::fs;
use std::io::Read;
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};
use uuid::Uuid;

const TEXT_LIMIT: usize = 64 * 1024;
const DOM_LIMIT: usize = 96 * 1024;
const A11Y_LIMIT: usize = 200;
const DOWNLOAD_WAIT: Duration = Duration::from_secs(12);

#[derive(Debug)]
pub struct BrowserRuntime {
    project_root: PathBuf,
    scope: ProjectScope,
    policy: UrlPolicy,
    headless: bool,
    geckodriver_bin: Option<PathBuf>,
    firefox_bin: Option<PathBuf>,
    profile_dir: PathBuf,
    download_dir: PathBuf,
    upload_dir: PathBuf,
    screenshot_dir: PathBuf,
    driver: Option<Child>,
    port: Option<u16>,
    session_id: Option<String>,
    firefox_pid: Option<u32>,
    client: Client,
    observations: HashMap<String, BrowserObservation>,
}

impl BrowserRuntime {
    pub fn new(project_root: &Path, scope: ProjectScope) -> Result<Self, String> {
        let roots = runtime_dirs(project_root)?;
        fs::create_dir_all(&roots.profile_dir).map_err(|err| err.to_string())?;
        fs::create_dir_all(&roots.download_dir).map_err(|err| err.to_string())?;
        fs::create_dir_all(&roots.upload_dir).map_err(|err| err.to_string())?;
        fs::create_dir_all(&roots.screenshot_dir).map_err(|err| err.to_string())?;
        let client = Client::builder()
            .timeout(Duration::from_secs(45))
            .no_proxy()
            .build()
            .map_err(|err| err.to_string())?;
        Ok(Self {
            project_root: project_root.to_path_buf(),
            scope,
            policy: UrlPolicy::production(),
            headless: default_headless(),
            geckodriver_bin: None,
            firefox_bin: None,
            profile_dir: roots.profile_dir,
            download_dir: roots.download_dir,
            upload_dir: roots.upload_dir,
            screenshot_dir: roots.screenshot_dir,
            driver: None,
            port: None,
            session_id: None,
            firefox_pid: None,
            client,
            observations: HashMap::new(),
        })
    }

    pub fn recorded_observation(&self, execution_id: &str) -> Option<BrowserObservation> {
        self.observations.get(execution_id).cloned()
    }

    pub async fn capture_observation(
        &mut self,
        execution_id: &str,
        tool_id: &str,
        output: &Value,
        cancel: &ExecutionCancel,
    ) -> Result<(), String> {
        if !is_browser_observation_tool(tool_id) {
            return Err("gözlem aracı değil".into());
        }
        if execution_id.trim().is_empty() {
            return Err("execution_id yok".into());
        }
        let session_id = self
            .session_id
            .clone()
            .ok_or_else(|| "browser_not_running".to_string())?;
        let metadata = self.page_metadata_inner(cancel).await?;
        let url = metadata
            .get("url")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let title = metadata
            .get("title")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        if url.trim().is_empty() {
            return Err("gözlenen URL yok".into());
        }
        if let Some(claimed) = output.pointer("/metadata/url").and_then(Value::as_str) {
            if claimed != url {
                return Err("çıktı URL'si runtime gözlemiyle uyuşmuyor".into());
            }
        }
        if let Some(claimed) = output.pointer("/metadata/title").and_then(Value::as_str) {
            if claimed != title {
                return Err("çıktı başlığı runtime gözlemiyle uyuşmuyor".into());
            }
        }
        let (content, truncated, _visible_text_hash, _dom_hash) =
            observation_content(tool_id, output)?;
        let content = redact_secrets(&content);
        let truncated = truncated || content.len() > BROWSER_CONTENT_LIMIT;
        let content = if content.len() > BROWSER_CONTENT_LIMIT {
            content.chars().take(BROWSER_CONTENT_LIMIT).collect()
        } else {
            content
        };
        let visible_text_hash = matches!(tool_id, "browser.get_page" | "browser.get_visible_text")
            .then(|| sha256_hex(content.as_bytes()));
        let dom_hash = (tool_id == "browser.get_dom").then(|| sha256_hex(content.as_bytes()));
        self.observations.insert(
            execution_id.to_string(),
            BrowserObservation {
                session_id_hash: hash_session_id(&session_id),
                url,
                title,
                content,
                content_truncated: truncated,
                visible_text_hash,
                dom_hash,
                observed_at: Utc::now().to_rfc3339_opts(SecondsFormat::Millis, true),
            },
        );
        Ok(())
    }

    pub fn allow_loopback_for_tests(&mut self) {
        self.policy.allow_loopback = true;
    }

    pub fn set_headless_for_tests(&mut self, headless: bool) {
        self.headless = headless;
    }

    pub fn set_binaries_for_tests(&mut self, geckodriver: PathBuf, firefox: Option<PathBuf>) {
        self.geckodriver_bin = Some(geckodriver);
        self.firefox_bin = firefox;
    }

    pub fn profile_dir(&self) -> &Path {
        &self.profile_dir
    }

    pub fn firefox_pid_for_tests(&self) -> Option<u32> {
        self.firefox_pid
    }

    pub async fn dispatch(
        &mut self,
        tool_id: &str,
        arguments: &Value,
        cancel: &ExecutionCancel,
    ) -> Result<Value, String> {
        if cancel.is_cancelled() {
            return Err("cancelled".into());
        }
        match tool_id {
            "browser.status" => self.status(cancel).await,
            "browser.launch" => self.launch(cancel).await,
            "browser.close" => self.close(cancel).await,
            "browser.restart" => {
                let _ = self.close(cancel).await;
                self.launch(cancel).await
            }
            "browser.tabs" => self.tabs(cancel).await,
            "browser.new_tab" => self.new_tab(arg_str(arguments, "url"), cancel).await,
            "browser.switch_tab" => {
                self.switch_tab(&arg_required(arguments, "handle")?, cancel)
                    .await
            }
            "browser.close_tab" => self.close_tab(arg_str(arguments, "handle"), cancel).await,
            "browser.navigate" => {
                self.navigate(&arg_required(arguments, "url")?, cancel)
                    .await
            }
            "browser.back" => self.history("back", cancel).await,
            "browser.forward" => self.history("forward", cancel).await,
            "browser.reload" => self.reload(cancel).await,
            "browser.wait" => self.wait_for(arguments, cancel).await,
            "browser.get_page" => self.get_page(cancel).await,
            "browser.get_dom" => self.get_dom(cancel).await,
            "browser.get_accessibility_tree" => self.get_accessibility_tree(cancel).await,
            "browser.get_visible_text" => self.get_visible_text(cancel).await,
            "browser.get_page_metadata" => self.get_page_metadata(cancel).await,
            "browser.get_screenshot" => self.get_screenshot(cancel).await,
            "browser.click" => {
                self.click(&arg_required(arguments, "selector")?, cancel)
                    .await
            }
            "browser.type" => {
                self.typed(
                    &arg_required(arguments, "selector")?,
                    &arg_required(arguments, "text")?,
                    arguments
                        .get("clear")
                        .and_then(Value::as_bool)
                        .unwrap_or(true),
                    cancel,
                )
                .await
            }
            "browser.select" => {
                self.select(
                    &arg_required(arguments, "selector")?,
                    arg_str(arguments, "value"),
                    arg_str(arguments, "label"),
                    cancel,
                )
                .await
            }
            "browser.scroll" => self.scroll(arguments, cancel).await,
            "browser.press_key" => {
                self.press_key(&arg_required(arguments, "key")?, cancel)
                    .await
            }
            "browser.hover" => {
                self.hover(&arg_required(arguments, "selector")?, cancel)
                    .await
            }
            "browser.fill_form" => self.fill_form(arguments, cancel).await,
            "browser.upload_file" => {
                self.upload_file(
                    &arg_required(arguments, "selector")?,
                    &arg_required(arguments, "path")?,
                    cancel,
                )
                .await
            }
            "browser.download_file" => self.download_file(arguments, cancel).await,
            _ => Err("unknown_browser_tool".into()),
        }
    }

    async fn status(&mut self, cancel: &ExecutionCancel) -> Result<Value, String> {
        let driver_alive = self.driver_alive();
        let session_alive = if driver_alive {
            self.session_alive(cancel).await?
        } else {
            false
        };
        Ok(json!({
            "ok": true,
            "available": find_geckodriver(self.geckodriver_bin.as_deref()).is_some()
                && find_firefox(self.firefox_bin.as_deref()).is_some(),
            "launched": session_alive,
            "driver_alive": driver_alive,
            "session_alive": session_alive,
            "headless": self.headless,
            "isolated_profile": true,
            "profile_dir": self.profile_dir,
            "user_profile_used": false,
            "runtime": "firefox-geckodriver-webdriver",
            "error_category": if session_alive { Value::Null } else { json!("browser_not_running") },
        }))
    }

    async fn launch(&mut self, cancel: &ExecutionCancel) -> Result<Value, String> {
        if self.session_alive(cancel).await? {
            return self.status(cancel).await;
        }
        self.shutdown_driver();
        let geckodriver = find_geckodriver(self.geckodriver_bin.as_deref())
            .ok_or_else(|| "browser_runtime_unavailable".to_string())?;
        let firefox = find_firefox(self.firefox_bin.as_deref())
            .ok_or_else(|| "browser_runtime_unavailable".to_string())?;
        let port = free_port()?;
        let mut command = Command::new(&geckodriver);
        command
            .arg("--host")
            .arg("127.0.0.1")
            .arg("--port")
            .arg(port.to_string())
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        let child = command
            .spawn()
            .map_err(|_| "browser_runtime_unavailable".to_string())?;
        self.driver = Some(child);
        self.port = Some(port);
        if let Err(reason) = wait_driver_ready(&self.client, port, cancel).await {
            self.shutdown_driver();
            return Err(reason);
        }
        let mut args = vec![
            "-no-remote".to_string(),
            "-profile".to_string(),
            self.profile_dir.display().to_string(),
        ];
        if self.headless {
            args.insert(0, "-headless".to_string());
        }
        let body = json!({
            "capabilities": {
                "alwaysMatch": {
                    "browserName": "firefox",
                    "acceptInsecureCerts": false,
                    "pageLoadStrategy": "normal",
                    "moz:firefoxOptions": {
                        "binary": firefox,
                        "args": args,
                        "prefs": {
                            "browser.shell.checkDefaultBrowser": false,
                            "browser.download.folderList": 2,
                            "browser.download.dir": self.download_dir.display().to_string(),
                            "browser.download.useDownloadDir": true,
                            "browser.download.manager.showWhenStarting": false,
                            "pdfjs.disabled": true,
                            "dom.file.createInChild": true
                        }
                    }
                }
            }
        });
        let response = match self
            .wd(reqwest::Method::POST, "/session", Some(body), cancel)
            .await
        {
            Ok(value) => value,
            Err(reason) => {
                self.shutdown_driver();
                return Err(reason);
            }
        };
        let session_id = match response.get("sessionId").and_then(Value::as_str) {
            Some(value) => value.to_string(),
            None => {
                self.shutdown_driver();
                return Err("browser_launch_failed".into());
            }
        };
        self.firefox_pid = response
            .get("capabilities")
            .and_then(|caps| caps.get("moz:processID"))
            .and_then(Value::as_u64)
            .map(|pid| pid as u32);
        self.session_id = Some(session_id);
        let _ = self
            .wd(
                reqwest::Method::POST,
                &format!("/session/{}/timeouts", self.session_id.as_ref().unwrap()),
                Some(json!({"implicit": 0, "pageLoad": 8000, "script": 10000})),
                cancel,
            )
            .await;
        self.status(cancel).await
    }

    async fn close(&mut self, cancel: &ExecutionCancel) -> Result<Value, String> {
        if let (Some(port), Some(session)) = (self.port, self.session_id.clone()) {
            let url = format!("http://127.0.0.1:{port}/session/{session}");
            let send = self.client.delete(url).send();
            tokio::select! {
                _ = cancel.cancelled() => {}
                _ = send => {}
            }
        }
        self.session_id = None;
        self.firefox_pid = None;
        self.shutdown_driver();
        Ok(json!({
            "ok": true,
            "launched": false,
            "isolated_profile": true
        }))
    }

    async fn tabs(&mut self, cancel: &ExecutionCancel) -> Result<Value, String> {
        self.ensure_session(cancel).await?;
        let handles = self.handles(cancel).await?;
        let current = self.current_handle(cancel).await.unwrap_or_default();
        let mut tabs = Vec::new();
        for handle in handles {
            self.switch_handle(&handle, cancel).await?;
            let meta = self.page_metadata_inner(cancel).await.unwrap_or(json!({}));
            tabs.push(json!({
                "handle": handle,
                "url": meta.get("url").cloned().unwrap_or(Value::Null),
                "title": meta.get("title").cloned().unwrap_or(Value::Null),
                "current": handle == current
            }));
        }
        if !current.is_empty() {
            let _ = self.switch_handle(&current, cancel).await;
        }
        Ok(json!({"ok": true, "tabs": tabs, "untrusted": true}))
    }

    async fn new_tab(
        &mut self,
        url: Option<String>,
        cancel: &ExecutionCancel,
    ) -> Result<Value, String> {
        self.ensure_session(cancel).await?;
        let created = self
            .session_wd(
                reqwest::Method::POST,
                "/window/new",
                Some(json!({"type": "tab"})),
                cancel,
            )
            .await?;
        let handle = created
            .get("handle")
            .and_then(Value::as_str)
            .ok_or_else(|| "tab_create_failed".to_string())?
            .to_string();
        self.switch_handle(&handle, cancel).await?;
        if let Some(url) = url {
            self.navigate(&url, cancel).await?;
        }
        Ok(json!({"ok": true, "handle": handle}))
    }

    async fn switch_tab(
        &mut self,
        handle: &str,
        cancel: &ExecutionCancel,
    ) -> Result<Value, String> {
        self.ensure_session(cancel).await?;
        self.switch_handle(handle, cancel).await?;
        Ok(json!({"ok": true, "handle": handle}))
    }

    async fn close_tab(
        &mut self,
        handle: Option<String>,
        cancel: &ExecutionCancel,
    ) -> Result<Value, String> {
        self.ensure_session(cancel).await?;
        if let Some(handle) = handle {
            self.switch_handle(&handle, cancel).await?;
        }
        self.session_wd(reqwest::Method::DELETE, "/window", None, cancel)
            .await?;
        let handles = self.handles(cancel).await.unwrap_or_default();
        if handles.is_empty() {
            self.session_id = None;
        } else {
            let _ = self.switch_handle(&handles[0], cancel).await;
        }
        Ok(json!({"ok": true, "remaining": handles.len()}))
    }

    async fn navigate(&mut self, url: &str, cancel: &ExecutionCancel) -> Result<Value, String> {
        self.ensure_session(cancel).await?;
        let safe = validate_navigation_url(url, &self.policy)?;
        preflight_redirects(&safe, &self.policy, cancel).await?;
        match self
            .session_wd(
                reqwest::Method::POST,
                "/url",
                Some(json!({"url": safe})),
                cancel,
            )
            .await
        {
            Ok(_) => {}
            Err(reason) => {
                self.enforce_current_url(cancel).await?;
                return Err(reason);
            }
        }
        self.enforce_current_url(cancel).await?;
        self.get_page_metadata(cancel).await
    }

    async fn history(
        &mut self,
        direction: &str,
        cancel: &ExecutionCancel,
    ) -> Result<Value, String> {
        self.ensure_session(cancel).await?;
        self.session_wd(
            reqwest::Method::POST,
            &format!("/{direction}"),
            Some(json!({})),
            cancel,
        )
        .await?;
        self.enforce_current_url(cancel).await?;
        self.get_page_metadata(cancel).await
    }

    async fn reload(&mut self, cancel: &ExecutionCancel) -> Result<Value, String> {
        self.ensure_session(cancel).await?;
        self.session_wd(reqwest::Method::POST, "/refresh", Some(json!({})), cancel)
            .await?;
        self.enforce_current_url(cancel).await?;
        self.get_page_metadata(cancel).await
    }

    async fn wait_for(
        &mut self,
        arguments: &Value,
        cancel: &ExecutionCancel,
    ) -> Result<Value, String> {
        self.ensure_session(cancel).await?;
        self.enforce_current_url(cancel).await?;
        let timeout_ms = arguments
            .get("timeout_ms")
            .and_then(Value::as_u64)
            .unwrap_or(5_000)
            .clamp(1, 14_000);
        let deadline = Instant::now() + Duration::from_millis(timeout_ms);
        loop {
            if cancel.is_cancelled() {
                return Err("cancelled".into());
            }
            if Instant::now() > deadline {
                return Err("timeout".into());
            }
            if self.wait_condition_met(arguments, cancel).await? {
                return Ok(json!({"ok": true, "matched": true}));
            }
            tokio::select! {
                _ = cancel.cancelled() => return Err("cancelled".into()),
                _ = tokio::time::sleep(Duration::from_millis(100)) => {}
            }
        }
    }

    async fn wait_condition_met(
        &mut self,
        arguments: &Value,
        cancel: &ExecutionCancel,
    ) -> Result<bool, String> {
        if let Some(selector) = arg_str(arguments, "selector") {
            return match self.find_element(&selector, cancel).await {
                Ok(_) => Ok(true),
                Err(reason) if reason == "element_not_found" => Ok(false),
                Err(reason) => Err(reason),
            };
        }
        if let Some(text) = arg_str(arguments, "text") {
            let visible = self.visible_text_inner(cancel).await?;
            return Ok(visible.contains(&text));
        }
        if let Some(url) = arg_str(arguments, "url_contains") {
            let current = self.current_url(cancel).await?;
            return Ok(current.contains(&url));
        }
        let ready = self
            .execute("return document.readyState", json!([]), cancel)
            .await?
            .as_str()
            .unwrap_or("")
            .to_string();
        Ok(ready == "complete" || ready == "interactive")
    }

    async fn get_page(&mut self, cancel: &ExecutionCancel) -> Result<Value, String> {
        let metadata = self.page_metadata_inner(cancel).await?;
        let text = self.visible_text_inner(cancel).await?;
        Ok(json!({
            "ok": true,
            "untrusted": true,
            "metadata": metadata,
            "visible_text": text,
        }))
    }

    async fn get_dom(&mut self, cancel: &ExecutionCancel) -> Result<Value, String> {
        self.ensure_session(cancel).await?;
        self.enforce_current_url(cancel).await?;
        let source = self
            .session_wd(reqwest::Method::GET, "/source", None, cancel)
            .await?;
        let html = source.as_str().unwrap_or("").to_string();
        let truncated = html.len() > DOM_LIMIT;
        let html = if truncated {
            html.chars().take(DOM_LIMIT).collect::<String>()
        } else {
            html
        };
        Ok(json!({
            "ok": true,
            "untrusted": true,
            "dom": redact_secrets(&html),
            "truncated": truncated
        }))
    }

    async fn get_accessibility_tree(&mut self, cancel: &ExecutionCancel) -> Result<Value, String> {
        self.ensure_session(cancel).await?;
        self.enforce_current_url(cancel).await?;
        let tree = self
            .execute(A11Y_SCRIPT, json!([A11Y_LIMIT]), cancel)
            .await?;
        let encoded = tree.to_string();
        let redacted = redact_secrets(&encoded);
        let tree = if redacted == "[redacted]" {
            json!("[redacted]")
        } else {
            tree
        };
        Ok(json!({
            "ok": true,
            "untrusted": true,
            "tree": tree
        }))
    }

    async fn get_visible_text(&mut self, cancel: &ExecutionCancel) -> Result<Value, String> {
        let text = self.visible_text_inner(cancel).await?;
        Ok(json!({
            "ok": true,
            "untrusted": true,
            "text": text,
            "truncated": text.len() >= TEXT_LIMIT
        }))
    }

    async fn get_page_metadata(&mut self, cancel: &ExecutionCancel) -> Result<Value, String> {
        let metadata = self.page_metadata_inner(cancel).await?;
        Ok(json!({"ok": true, "untrusted": true, "metadata": metadata}))
    }

    async fn get_screenshot(&mut self, cancel: &ExecutionCancel) -> Result<Value, String> {
        self.ensure_session(cancel).await?;
        self.enforce_current_url(cancel).await?;
        let encoded = self
            .session_wd(reqwest::Method::GET, "/screenshot", None, cancel)
            .await?;
        let b64 = encoded
            .as_str()
            .ok_or_else(|| "screenshot_failed".to_string())?;
        let bytes = decode_base64(b64)?;
        let name = format!("shot-{}.png", Uuid::new_v4().simple());
        let path = self.screenshot_dir.join(&name);
        fs::write(&path, &bytes).map_err(|err| err.to_string())?;
        let project_copy = self
            .project_root
            .join("var/browser-screenshots")
            .join(&name);
        if let Some(parent) = project_copy.parent() {
            let _ = fs::create_dir_all(parent);
        }
        let stored = if fs::write(&project_copy, &bytes).is_ok() {
            project_copy
        } else {
            path
        };
        Ok(json!({
            "ok": true,
            "untrusted": true,
            "path": stored,
            "sha256": hex_sha256(&bytes),
            "bytes": bytes.len(),
            "media_type": "image/png"
        }))
    }

    async fn click(&mut self, selector: &str, cancel: &ExecutionCancel) -> Result<Value, String> {
        let element = self.find_element(selector, cancel).await?;
        self.session_wd(
            reqwest::Method::POST,
            &format!("/element/{element}/click"),
            Some(json!({})),
            cancel,
        )
        .await?;
        self.enforce_current_url(cancel).await?;
        Ok(json!({"ok": true, "selector": selector}))
    }

    async fn typed(
        &mut self,
        selector: &str,
        text: &str,
        clear: bool,
        cancel: &ExecutionCancel,
    ) -> Result<Value, String> {
        let element = self.find_element(selector, cancel).await?;
        if clear {
            let _ = self
                .session_wd(
                    reqwest::Method::POST,
                    &format!("/element/{element}/clear"),
                    Some(json!({})),
                    cancel,
                )
                .await;
        }
        self.session_wd(
            reqwest::Method::POST,
            &format!("/element/{element}/value"),
            Some(json!({"text": text})),
            cancel,
        )
        .await?;
        Ok(json!({"ok": true, "selector": selector}))
    }

    async fn select(
        &mut self,
        selector: &str,
        value: Option<String>,
        label: Option<String>,
        cancel: &ExecutionCancel,
    ) -> Result<Value, String> {
        if value.is_none() && label.is_none() {
            return Err("select_value_required".into());
        }
        self.execute(SELECT_SCRIPT, json!([selector, value, label]), cancel)
            .await?;
        Ok(json!({"ok": true, "selector": selector}))
    }

    async fn scroll(
        &mut self,
        arguments: &Value,
        cancel: &ExecutionCancel,
    ) -> Result<Value, String> {
        let x = arguments.get("x").and_then(Value::as_i64).unwrap_or(0);
        let y = arguments.get("y").and_then(Value::as_i64).unwrap_or(600);
        if let Some(selector) = arg_str(arguments, "selector") {
            self.execute(SCROLL_ELEMENT_SCRIPT, json!([selector, x, y]), cancel)
                .await?;
        } else {
            self.execute(
                "window.scrollBy(arguments[0], arguments[1]); return true;",
                json!([x, y]),
                cancel,
            )
            .await?;
        }
        Ok(json!({"ok": true, "x": x, "y": y}))
    }

    async fn press_key(&mut self, key: &str, cancel: &ExecutionCancel) -> Result<Value, String> {
        let value = webdriver_key(key)?;
        self.ensure_session(cancel).await?;
        self.session_wd(
            reqwest::Method::POST,
            "/actions",
            Some(json!({
                "actions": [{
                    "type": "key",
                    "id": "keyboard",
                    "actions": [
                        {"type": "keyDown", "value": value},
                        {"type": "keyUp", "value": value}
                    ]
                }]
            })),
            cancel,
        )
        .await?;
        let _ = self
            .session_wd(reqwest::Method::DELETE, "/actions", None, cancel)
            .await;
        self.enforce_current_url(cancel).await?;
        Ok(json!({"ok": true, "key": key}))
    }

    async fn hover(&mut self, selector: &str, cancel: &ExecutionCancel) -> Result<Value, String> {
        let element = self.find_element(selector, cancel).await?;
        self.session_wd(
            reqwest::Method::POST,
            "/actions",
            Some(json!({
                "actions": [{
                    "type": "pointer",
                    "id": "mouse",
                    "parameters": {"pointerType": "mouse"},
                    "actions": [{
                        "type": "pointerMove",
                        "duration": 0,
                        "origin": {"element-6066-11e4-a52e-4f735466cecf": element},
                        "x": 0,
                        "y": 0
                    }]
                }]
            })),
            cancel,
        )
        .await?;
        Ok(json!({"ok": true, "selector": selector}))
    }

    async fn fill_form(
        &mut self,
        arguments: &Value,
        cancel: &ExecutionCancel,
    ) -> Result<Value, String> {
        let fields = arguments
            .get("fields")
            .and_then(Value::as_array)
            .ok_or_else(|| "fields_required".to_string())?;
        let mut filled = Vec::new();
        for field in fields {
            let selector = field
                .get("selector")
                .and_then(Value::as_str)
                .ok_or_else(|| "selector_required".to_string())?;
            let text = field
                .get("text")
                .and_then(Value::as_str)
                .ok_or_else(|| "text_required".to_string())?;
            self.typed(selector, text, true, cancel).await?;
            filled.push(selector.to_string());
        }
        Ok(json!({"ok": true, "filled": filled, "submitted": false}))
    }

    async fn upload_file(
        &mut self,
        selector: &str,
        path: &str,
        cancel: &ExecutionCancel,
    ) -> Result<Value, String> {
        let (mut file, resolved, _) = self.scope.open_file(path)?;
        let mut bytes = Vec::new();
        file.read_to_end(&mut bytes)
            .map_err(|err| err.to_string())?;
        crate::os_scope::reject_hardlink_on_file(&file)?;
        let name = resolved
            .file_name()
            .and_then(|item| item.to_str())
            .ok_or_else(|| "invalid_path".to_string())?;
        if is_executable_name(name) {
            return Err("upload_executable_rejected".into());
        }
        let staged = self
            .upload_dir
            .join(format!("{}-{name}", Uuid::new_v4().simple()));
        fs::write(&staged, bytes).map_err(|err| err.to_string())?;
        let element = self.find_element(selector, cancel).await?;
        self.session_wd(
            reqwest::Method::POST,
            &format!("/element/{element}/value"),
            Some(json!({"text": staged.display().to_string()})),
            cancel,
        )
        .await?;
        Ok(json!({
            "ok": true,
            "selector": selector,
            "path": resolved,
            "executed": false
        }))
    }

    async fn download_file(
        &mut self,
        arguments: &Value,
        cancel: &ExecutionCancel,
    ) -> Result<Value, String> {
        self.ensure_session(cancel).await?;
        let before = list_files(&self.download_dir)?;
        if let Some(url) = arg_str(arguments, "url") {
            self.navigate(&url, cancel).await?;
        } else if let Some(selector) = arg_str(arguments, "selector") {
            self.click(&selector, cancel).await?;
        } else {
            return Err("download_target_required".into());
        }
        let deadline = Instant::now() + DOWNLOAD_WAIT;
        let wanted = arg_str(arguments, "filename");
        loop {
            if cancel.is_cancelled() {
                return Err("cancelled".into());
            }
            if Instant::now() > deadline {
                return Err("download_timeout".into());
            }
            let now = list_files(&self.download_dir)?;
            if let Some(found) = now.iter().find(|path| {
                let name = path
                    .file_name()
                    .and_then(|item| item.to_str())
                    .unwrap_or("");
                if name.ends_with(".part") || name.ends_with(".crdownload") {
                    return false;
                }
                if before.iter().any(|old| old == *path) {
                    return false;
                }
                wanted.as_ref().map(|item| name == item).unwrap_or(true)
            }) {
                if is_executable_name(
                    found
                        .file_name()
                        .and_then(|item| item.to_str())
                        .unwrap_or(""),
                ) {
                    let _ = fs::remove_file(found);
                    return Err("download_executable_rejected".into());
                }
                let dest_dir = self.project_root.join("var/browser-downloads");
                fs::create_dir_all(&dest_dir).map_err(|err| err.to_string())?;
                let dest = dest_dir.join(found.file_name().unwrap());
                fs::copy(found, &dest).map_err(|err| err.to_string())?;
                return Ok(json!({
                    "ok": true,
                    "path": dest,
                    "executed": false
                }));
            }
            tokio::select! {
                _ = cancel.cancelled() => return Err("cancelled".into()),
                _ = tokio::time::sleep(Duration::from_millis(150)) => {}
            }
        }
    }

    async fn visible_text_inner(&mut self, cancel: &ExecutionCancel) -> Result<String, String> {
        self.ensure_session(cancel).await?;
        self.enforce_current_url(cancel).await?;
        let value = self
            .execute(
                "return (document.body && document.body.innerText) ? document.body.innerText : '';",
                json!([]),
                cancel,
            )
            .await?;
        let mut text = value.as_str().unwrap_or("").to_string();
        if text.len() > TEXT_LIMIT {
            text = text.chars().take(TEXT_LIMIT).collect();
        }
        Ok(redact_secrets(&text))
    }

    async fn page_metadata_inner(&mut self, cancel: &ExecutionCancel) -> Result<Value, String> {
        self.ensure_session(cancel).await?;
        self.enforce_current_url(cancel).await?;
        let url = self.current_url(cancel).await?;
        let title = self.current_title(cancel).await?;
        let ready = self
            .execute("return document.readyState", json!([]), cancel)
            .await
            .ok()
            .and_then(|value| value.as_str().map(ToOwned::to_owned))
            .unwrap_or_default();
        Ok(json!({
            "url": url,
            "title": redact_secrets(&title),
            "ready_state": ready
        }))
    }

    async fn find_element(
        &mut self,
        selector: &str,
        cancel: &ExecutionCancel,
    ) -> Result<String, String> {
        self.ensure_session(cancel).await?;
        if selector.trim().is_empty() {
            return Err("invalid_selector".into());
        }
        match self
            .session_wd(
                reqwest::Method::POST,
                "/element",
                Some(json!({"using": "css selector", "value": selector})),
                cancel,
            )
            .await
        {
            Ok(value) => element_id(&value),
            Err(reason) => Err(reason),
        }
    }

    async fn execute(
        &mut self,
        script: &str,
        args: Value,
        cancel: &ExecutionCancel,
    ) -> Result<Value, String> {
        self.ensure_session(cancel).await?;
        self.session_wd(
            reqwest::Method::POST,
            "/execute/sync",
            Some(json!({"script": script, "args": args})),
            cancel,
        )
        .await
    }

    async fn enforce_current_url(&mut self, cancel: &ExecutionCancel) -> Result<(), String> {
        let url = self.current_url(cancel).await?;
        if let Err(reason) = validate_current_url(&url, &self.policy) {
            let _ = self
                .session_wd(
                    reqwest::Method::POST,
                    "/url",
                    Some(json!({"url": "about:blank"})),
                    cancel,
                )
                .await;
            return Err(reason);
        }
        Ok(())
    }

    async fn current_url(&mut self, cancel: &ExecutionCancel) -> Result<String, String> {
        let value = self
            .session_wd(reqwest::Method::GET, "/url", None, cancel)
            .await?;
        Ok(value.as_str().unwrap_or("").to_string())
    }

    async fn current_title(&mut self, cancel: &ExecutionCancel) -> Result<String, String> {
        let value = self
            .session_wd(reqwest::Method::GET, "/title", None, cancel)
            .await?;
        Ok(value.as_str().unwrap_or("").to_string())
    }

    async fn handles(&mut self, cancel: &ExecutionCancel) -> Result<Vec<String>, String> {
        let value = self
            .session_wd(reqwest::Method::GET, "/window/handles", None, cancel)
            .await?;
        Ok(value
            .as_array()
            .map(|items| {
                items
                    .iter()
                    .filter_map(Value::as_str)
                    .map(ToOwned::to_owned)
                    .collect()
            })
            .unwrap_or_default())
    }

    async fn current_handle(&mut self, cancel: &ExecutionCancel) -> Result<String, String> {
        let value = self
            .session_wd(reqwest::Method::GET, "/window", None, cancel)
            .await?;
        Ok(value.as_str().unwrap_or("").to_string())
    }

    async fn switch_handle(
        &mut self,
        handle: &str,
        cancel: &ExecutionCancel,
    ) -> Result<(), String> {
        self.session_wd(
            reqwest::Method::POST,
            "/window",
            Some(json!({"handle": handle})),
            cancel,
        )
        .await?;
        Ok(())
    }

    async fn ensure_session(&mut self, cancel: &ExecutionCancel) -> Result<(), String> {
        if cancel.is_cancelled() {
            return Err("cancelled".into());
        }
        if self.session_id.is_none() && self.port.is_none() {
            return Err("browser_not_running".into());
        }
        if !self.driver_alive() {
            self.session_id = None;
            return Err("browser_process_exited".into());
        }
        if self.session_id.is_none() {
            return Err("browser_not_running".into());
        }
        match self.session_alive(cancel).await {
            Ok(true) => Ok(()),
            Ok(false) => {
                self.session_id = None;
                Err("browser_process_exited".into())
            }
            Err(reason) => Err(reason),
        }
    }

    async fn session_alive(&mut self, cancel: &ExecutionCancel) -> Result<bool, String> {
        if cancel.is_cancelled() {
            return Err("cancelled".into());
        }
        let (Some(port), Some(session)) = (self.port, self.session_id.clone()) else {
            return Ok(false);
        };
        let url = format!("http://127.0.0.1:{port}/session/{session}/url");
        let send = self.client.get(url).send();
        tokio::select! {
            _ = cancel.cancelled() => Err("cancelled".into()),
            result = send => Ok(result.map(|resp| resp.status().is_success()).unwrap_or(false)),
        }
    }

    fn driver_alive(&mut self) -> bool {
        match self.driver.as_mut() {
            Some(child) => matches!(child.try_wait(), Ok(None)),
            None => false,
        }
    }

    fn shutdown_driver(&mut self) {
        if let Some(mut child) = self.driver.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
        self.port = None;
        if let Some(pid) = self.firefox_pid.take() {
            unsafe {
                libc::kill(pid as i32, libc::SIGTERM);
            }
        }
    }

    async fn session_wd(
        &mut self,
        method: reqwest::Method,
        path: &str,
        body: Option<Value>,
        cancel: &ExecutionCancel,
    ) -> Result<Value, String> {
        let session = self
            .session_id
            .clone()
            .ok_or_else(|| "browser_not_running".to_string())?;
        self.wd(method, &format!("/session/{session}{path}"), body, cancel)
            .await
    }

    async fn wd(
        &mut self,
        method: reqwest::Method,
        path: &str,
        body: Option<Value>,
        cancel: &ExecutionCancel,
    ) -> Result<Value, String> {
        if cancel.is_cancelled() {
            return Err("cancelled".into());
        }
        let port = self
            .port
            .ok_or_else(|| "browser_runtime_unavailable".to_string())?;
        let url = format!("http://127.0.0.1:{port}{path}");
        let mut request = self.client.request(method, url);
        if let Some(body) = body {
            request = request.json(&body);
        }
        let send = request.send();
        let response = tokio::select! {
            _ = cancel.cancelled() => return Err("cancelled".into()),
            result = send => result.map_err(|err| {
                if err.is_timeout() {
                    "timeout".to_string()
                } else {
                    "browser_runtime_unavailable".to_string()
                }
            })?,
        };
        let status = response.status();
        let payload: Value = tokio::select! {
            _ = cancel.cancelled() => return Err("cancelled".into()),
            result = response.json() => result.unwrap_or_else(|_| json!({"value": {"error": "invalid_response"}})),
        };
        if status.is_success() {
            return Ok(payload.get("value").cloned().unwrap_or(Value::Null));
        }
        Err(map_webdriver_error(&payload))
    }
}

impl Drop for BrowserRuntime {
    fn drop(&mut self) {
        self.shutdown_driver();
    }
}

struct RuntimeDirs {
    profile_dir: PathBuf,
    download_dir: PathBuf,
    upload_dir: PathBuf,
    screenshot_dir: PathBuf,
}

fn runtime_dirs(project_root: &Path) -> Result<RuntimeDirs, String> {
    let token = short_token(project_root);
    if snap_firefox_present() {
        let home = std::env::var("HOME").map_err(|_| "home_missing".to_string())?;
        let base = PathBuf::from(home)
            .join("snap/firefox/common/maraton-browser")
            .join(&token);
        Ok(RuntimeDirs {
            profile_dir: base.join("profile"),
            download_dir: base.join("downloads"),
            upload_dir: base.join("uploads"),
            screenshot_dir: base.join("screenshots"),
        })
    } else {
        let base = project_root.join("var/browser-runtime").join(&token);
        Ok(RuntimeDirs {
            profile_dir: project_root.join("var/browser-profile"),
            download_dir: base.join("downloads"),
            upload_dir: base.join("uploads"),
            screenshot_dir: project_root.join("var/browser-screenshots"),
        })
    }
}

fn snap_firefox_present() -> bool {
    Path::new("/snap/firefox/current/usr/lib/firefox/firefox").exists()
        || Path::new("/snap/bin/firefox").exists()
}

fn find_geckodriver(override_bin: Option<&Path>) -> Option<PathBuf> {
    if let Some(path) = override_bin {
        return path.exists().then(|| path.to_path_buf());
    }
    for candidate in [
        "/snap/bin/geckodriver",
        "/usr/bin/geckodriver",
        "/usr/local/bin/geckodriver",
    ] {
        let path = PathBuf::from(candidate);
        if path.exists() {
            return Some(path);
        }
    }
    None
}

fn find_firefox(override_bin: Option<&Path>) -> Option<PathBuf> {
    if let Some(path) = override_bin {
        return path.exists().then(|| path.to_path_buf());
    }
    for candidate in [
        "/snap/firefox/current/usr/lib/firefox/firefox",
        "/usr/lib/firefox/firefox",
        "/usr/bin/firefox",
    ] {
        let path = PathBuf::from(candidate);
        if path.is_file() && is_elf(&path) {
            return Some(path);
        }
    }
    None
}

fn is_elf(path: &Path) -> bool {
    let mut file = match fs::File::open(path) {
        Ok(file) => file,
        Err(_) => return false,
    };
    let mut magic = [0u8; 4];
    file.read_exact(&mut magic).is_ok() && magic == [0x7f, b'E', b'L', b'F']
}

fn default_headless() -> bool {
    std::env::var("MARATON_BROWSER_HEADLESS")
        .map(|value| value != "0")
        .unwrap_or_else(|_| {
            std::env::var_os("WAYLAND_DISPLAY").is_none() && std::env::var_os("DISPLAY").is_none()
        })
}

fn free_port() -> Result<u16, String> {
    let listener = TcpListener::bind("127.0.0.1:0").map_err(|err| err.to_string())?;
    Ok(listener.local_addr().map_err(|err| err.to_string())?.port())
}

async fn wait_driver_ready(
    client: &Client,
    port: u16,
    cancel: &ExecutionCancel,
) -> Result<(), String> {
    let deadline = Instant::now() + Duration::from_secs(8);
    let url = format!("http://127.0.0.1:{port}/status");
    loop {
        if cancel.is_cancelled() {
            return Err("cancelled".into());
        }
        if Instant::now() > deadline {
            return Err("browser_runtime_unavailable".into());
        }
        if let Ok(response) = client.get(&url).send().await {
            if response.status().is_success() {
                return Ok(());
            }
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

fn map_webdriver_error(payload: &Value) -> String {
    let error = payload
        .pointer("/value/error")
        .and_then(Value::as_str)
        .unwrap_or("browser_error");
    match error {
        "no such element" | "no such window" | "stale element reference" => {
            "element_not_found".into()
        }
        "invalid selector" => "invalid_selector".into(),
        "timeout" | "script timeout" | "page load timeout" => "timeout".into(),
        "invalid session id" | "session not created" => "browser_session_invalid".into(),
        "unknown error" | "javascript error" => "browser_error".into(),
        other => other.replace(' ', "_"),
    }
}

fn element_id(value: &Value) -> Result<String, String> {
    value
        .as_object()
        .and_then(|map| map.values().next())
        .and_then(Value::as_str)
        .map(ToOwned::to_owned)
        .ok_or_else(|| "element_not_found".to_string())
}

fn arg_str(arguments: &Value, key: &str) -> Option<String> {
    arguments
        .get(key)
        .and_then(Value::as_str)
        .map(ToOwned::to_owned)
}

fn arg_required(arguments: &Value, key: &str) -> Result<String, String> {
    arg_str(arguments, key).ok_or_else(|| format!("{key}_required"))
}

fn webdriver_key(key: &str) -> Result<String, String> {
    let mapped = match key {
        "Enter" | "enter" => "\u{E007}",
        "Tab" | "tab" => "\u{E004}",
        "Escape" | "escape" | "Esc" => "\u{E00C}",
        "Backspace" | "backspace" => "\u{E003}",
        "ArrowDown" | "Down" => "\u{E015}",
        "ArrowUp" | "Up" => "\u{E013}",
        "ArrowLeft" | "Left" => "\u{E012}",
        "ArrowRight" | "Right" => "\u{E014}",
        " " | "Space" | "space" => " ",
        other if other.chars().count() == 1 => other,
        _ => return Err("unsupported_key".into()),
    };
    Ok(mapped.to_string())
}

fn is_executable_name(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    [
        ".exe", ".bat", ".cmd", ".com", ".msi", ".sh", ".bash", ".bin", ".run", ".apk", ".dll",
        ".so",
    ]
    .iter()
    .any(|ext| lower.ends_with(ext))
}

fn list_files(dir: &Path) -> Result<Vec<PathBuf>, String> {
    let mut files = Vec::new();
    if !dir.exists() {
        return Ok(files);
    }
    for entry in fs::read_dir(dir).map_err(|err| err.to_string())? {
        let entry = entry.map_err(|err| err.to_string())?;
        if entry.path().is_file() {
            files.push(entry.path());
        }
    }
    Ok(files)
}

fn hex_sha256(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    digest.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn decode_base64(input: &str) -> Result<Vec<u8>, String> {
    fn val(byte: u8) -> Option<u8> {
        match byte {
            b'A'..=b'Z' => Some(byte - b'A'),
            b'a'..=b'z' => Some(byte - b'a' + 26),
            b'0'..=b'9' => Some(byte - b'0' + 52),
            b'+' => Some(62),
            b'/' => Some(63),
            _ => None,
        }
    }
    let clean: Vec<u8> = input
        .bytes()
        .filter(|byte| !byte.is_ascii_whitespace())
        .collect();
    if clean.len() % 4 != 0 {
        return Err("screenshot_decode_failed".into());
    }
    let mut out = Vec::new();
    for chunk in clean.chunks(4) {
        let pad = chunk.iter().filter(|byte| **byte == b'=').count();
        let a = val(chunk[0]).ok_or_else(|| "screenshot_decode_failed".to_string())?;
        let b = val(chunk[1]).ok_or_else(|| "screenshot_decode_failed".to_string())?;
        let c = if chunk[2] == b'=' {
            0
        } else {
            val(chunk[2]).ok_or_else(|| "screenshot_decode_failed".to_string())?
        };
        let d = if chunk[3] == b'=' {
            0
        } else {
            val(chunk[3]).ok_or_else(|| "screenshot_decode_failed".to_string())?
        };
        out.push((a << 2) | (b >> 4));
        if pad < 2 {
            out.push((b << 4) | (c >> 2));
        }
        if pad < 1 {
            out.push((c << 6) | d);
        }
    }
    Ok(out)
}

fn short_token(path: &Path) -> String {
    let digest = Sha256::digest(path.display().to_string().as_bytes());
    digest
        .iter()
        .take(8)
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

const A11Y_SCRIPT: &str = r#"
const limit = arguments[0] || 200;
let count = 0;
function visible(el) {
  const style = window.getComputedStyle(el);
  return style && style.visibility !== 'hidden' && style.display !== 'none';
}
function nameOf(el) {
  return el.getAttribute('aria-label') || el.getAttribute('alt') || el.getAttribute('placeholder') || el.getAttribute('name') || (el.innerText || '').trim().slice(0, 120);
}
function walk(el, depth) {
  if (!el || count >= limit || depth > 12) return null;
  count += 1;
  const children = [];
  for (const child of Array.from(el.children || [])) {
    const node = walk(child, depth + 1);
    if (node) children.push(node);
  }
  return {
    tag: (el.tagName || '').toLowerCase(),
    role: el.getAttribute('role') || null,
    name: nameOf(el),
    id: el.id || null,
    type: el.getAttribute('type') || null,
    href: el.getAttribute('href') || null,
    disabled: !!el.disabled,
    visible: visible(el),
    children
  };
}
return walk(document.body, 0);
"#;

const SELECT_SCRIPT: &str = r#"
const selector = arguments[0];
const value = arguments[1];
const label = arguments[2];
const el = document.querySelector(selector);
if (!el) throw new Error('element_not_found');
const options = Array.from(el.options || []);
let match = null;
if (value) match = options.find(opt => opt.value === value);
if (!match && label) match = options.find(opt => (opt.textContent || '').trim() === label);
if (!match) throw new Error('element_not_found');
el.value = match.value;
el.dispatchEvent(new Event('input', {bubbles: true}));
el.dispatchEvent(new Event('change', {bubbles: true}));
return true;
"#;

const SCROLL_ELEMENT_SCRIPT: &str = r#"
const el = document.querySelector(arguments[0]);
if (!el) throw new Error('element_not_found');
el.scrollBy(arguments[1] || 0, arguments[2] || 0);
return true;
"#;

fn observation_content(
    tool_id: &str,
    output: &Value,
) -> Result<(String, bool, Option<String>, Option<String>), String> {
    match tool_id {
        "browser.get_page" => {
            let text = output
                .get("visible_text")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let hash = sha256_hex(text.as_bytes());
            Ok((text.clone(), text.len() >= TEXT_LIMIT, Some(hash), None))
        }
        "browser.get_visible_text" => {
            let text = output
                .get("text")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let truncated = output
                .get("truncated")
                .and_then(Value::as_bool)
                .unwrap_or(text.len() >= TEXT_LIMIT);
            let hash = sha256_hex(text.as_bytes());
            Ok((text, truncated, Some(hash), None))
        }
        "browser.get_dom" => {
            let dom = output
                .get("dom")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let truncated = output
                .get("truncated")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let hash = sha256_hex(dom.as_bytes());
            Ok((dom, truncated, None, Some(hash)))
        }
        "browser.get_accessibility_tree" => {
            let tree = output
                .get("tree")
                .map(ToString::to_string)
                .unwrap_or_default();
            Ok((tree, false, None, None))
        }
        "browser.get_page_metadata" => {
            let title = output
                .pointer("/metadata/title")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            Ok((title, false, None, None))
        }
        "browser.get_screenshot" => {
            let digest = output
                .get("sha256")
                .and_then(Value::as_str)
                .ok_or_else(|| "screenshot hash yok".to_string())?;
            if digest.len() != 64 {
                return Err("screenshot hash geçersiz".into());
            }
            Ok((digest.to_string(), false, None, None))
        }
        _ => Err("gözlem aracı değil".into()),
    }
}

async fn preflight_redirects(
    initial_url: &str,
    policy: &UrlPolicy,
    cancel: &ExecutionCancel,
) -> Result<(), String> {
    let client = match Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(3))
        .build()
    {
        Ok(client) => client,
        Err(_) => return Ok(()),
    };
    let mut current = match reqwest::Url::parse(initial_url) {
        Ok(url) => url,
        Err(_) => return Ok(()),
    };
    for _ in 0..10 {
        if cancel.is_cancelled() {
            return Err("cancelled".into());
        }
        let response = tokio::select! {
            _ = cancel.cancelled() => return Err("cancelled".into()),
            result = client.head(current.clone()).send() => match result {
                Ok(resp) => resp,
                Err(_) => return Ok(()),
            },
        };
        if !response.status().is_redirection() {
            return Ok(());
        }
        let Some(location) = response
            .headers()
            .get(reqwest::header::LOCATION)
            .and_then(|value| value.to_str().ok())
        else {
            return Ok(());
        };
        let next = match current.join(location) {
            Ok(url) => url,
            Err(_) => {
                // Validate raw header value so malformed or non-HTTP schemes fail closed.
                validate_navigation_url(location, policy)?;
                return Ok(());
            }
        };
        let safe_next = validate_navigation_url(next.as_str(), policy)?;
        current = match reqwest::Url::parse(&safe_next) {
            Ok(url) => url,
            Err(_) => return Ok(()),
        };
    }
    Ok(())
}
