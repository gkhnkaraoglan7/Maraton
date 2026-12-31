use crate::execution::{ExecutionResult, ExecutionStatus};
use serde_json::Value;
use sha2::{Digest, Sha256};

pub const BROWSER_CONTENT_LIMIT: usize = 64 * 1024;

/// Gateway'in gerçek Browser Runtime gözlemi ve audit kaydından ürettiği makbuz.
/// Dışarıdan JSON ile kurulamaz; alanlar kapalıdır.
#[derive(Debug, Clone)]
pub struct BrowserExecutionReceipt {
    task_id: String,
    execution_id: String,
    tool_id: String,
    session_id_hash: String,
    url: String,
    title: String,
    content: String,
    content_hash: String,
    content_truncated: bool,
    visible_text_hash: Option<String>,
    dom_hash: Option<String>,
    observed_at: String,
    timed_out: bool,
    cancelled: bool,
    execution_status: String,
    handler_invoked: bool,
    audit_matched: bool,
}

#[derive(Debug, Clone)]
pub struct BrowserObservation {
    pub session_id_hash: String,
    pub url: String,
    pub title: String,
    pub content: String,
    pub content_truncated: bool,
    pub visible_text_hash: Option<String>,
    pub dom_hash: Option<String>,
    pub observed_at: String,
}

impl BrowserExecutionReceipt {
    pub(crate) fn issue(
        result: &ExecutionResult,
        observation: &BrowserObservation,
        audit_matched: bool,
    ) -> Result<Self, String> {
        if !is_browser_observation_tool(&result.tool_id) {
            return Err("browser makbuzu yalnızca gerçek sayfa gözleminden üretilir".into());
        }
        if !result.handler_invoked {
            return Err("handler çalışmadan browser makbuzu üretilemez".into());
        }
        if !audit_matched {
            return Err("execution audit kaydı browser makbuzuyla eşleşmiyor".into());
        }
        if result.idempotency_result == "replayed" || result.idempotency_result == "retry_blocked" {
            return Err("replay veya tekrar yeni browser kanıtı üretemez".into());
        }
        if matches!(
            result.status,
            ExecutionStatus::Denied | ExecutionStatus::Pending | ExecutionStatus::Running
        ) {
            return Err("başlamamış browser işleminden makbuz üretilemez".into());
        }
        if observation.session_id_hash.len() != 64
            || observation.url.trim().is_empty()
            || observation.observed_at.trim().is_empty()
        {
            return Err("browser gözlemi eksik".into());
        }
        Ok(Self {
            task_id: result.task_id.clone(),
            execution_id: result.execution_id.clone(),
            tool_id: result.tool_id.clone(),
            session_id_hash: observation.session_id_hash.clone(),
            url: observation.url.clone(),
            title: observation.title.clone(),
            content: observation.content.clone(),
            content_hash: sha256_hex(observation.content.as_bytes()),
            content_truncated: observation.content_truncated,
            visible_text_hash: observation.visible_text_hash.clone(),
            dom_hash: observation.dom_hash.clone(),
            observed_at: observation.observed_at.clone(),
            timed_out: result.status == ExecutionStatus::TimedOut,
            cancelled: result.status == ExecutionStatus::Cancelled,
            execution_status: result.status.as_str().to_string(),
            handler_invoked: result.handler_invoked,
            audit_matched,
        })
    }

    pub fn task_id(&self) -> &str {
        &self.task_id
    }
    pub fn execution_id(&self) -> &str {
        &self.execution_id
    }
    pub fn tool_id(&self) -> &str {
        &self.tool_id
    }
    pub fn session_id_hash(&self) -> &str {
        &self.session_id_hash
    }
    pub fn url(&self) -> &str {
        &self.url
    }
    pub fn title(&self) -> &str {
        &self.title
    }
    pub fn content(&self) -> &str {
        &self.content
    }
    pub fn content_hash(&self) -> &str {
        &self.content_hash
    }
    pub fn content_truncated(&self) -> bool {
        self.content_truncated
    }
    pub fn visible_text_hash(&self) -> Option<&str> {
        self.visible_text_hash.as_deref()
    }
    pub fn dom_hash(&self) -> Option<&str> {
        self.dom_hash.as_deref()
    }
    pub fn observed_at(&self) -> &str {
        &self.observed_at
    }
    pub fn timed_out(&self) -> bool {
        self.timed_out
    }
    pub fn cancelled(&self) -> bool {
        self.cancelled
    }
    pub fn execution_status(&self) -> &str {
        &self.execution_status
    }
    pub fn handler_invoked(&self) -> bool {
        self.handler_invoked
    }
    pub fn audit_matched(&self) -> bool {
        self.audit_matched
    }
}

pub fn is_browser_observation_tool(tool_id: &str) -> bool {
    matches!(
        tool_id,
        "browser.get_page"
            | "browser.get_page_metadata"
            | "browser.get_visible_text"
            | "browser.get_dom"
            | "browser.get_accessibility_tree"
            | "browser.get_screenshot"
    )
}

pub(crate) fn observation_matches_output(observation: &BrowserObservation, output: &Value) -> bool {
    let url = output
        .pointer("/metadata/url")
        .or_else(|| output.get("url"))
        .and_then(Value::as_str);
    let title = output
        .pointer("/metadata/title")
        .or_else(|| output.get("title"))
        .and_then(Value::as_str);
    if let Some(url) = url {
        if url != observation.url {
            return false;
        }
    }
    if let Some(title) = title {
        if title != observation.title {
            return false;
        }
    }
    if let Some(text) = output.get("visible_text").and_then(Value::as_str) {
        if crate::os_scope::redact_secrets(text) != observation.content {
            return false;
        }
    }
    if let Some(text) = output.get("text").and_then(Value::as_str) {
        if crate::os_scope::redact_secrets(text) != observation.content {
            return false;
        }
    }
    if let Some(dom) = output.get("dom").and_then(Value::as_str) {
        if crate::os_scope::redact_secrets(dom) != observation.content {
            return false;
        }
    }
    true
}

pub(crate) fn hash_session_id(session_id: &str) -> String {
    sha256_hex(session_id.as_bytes())
}

pub(crate) fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    digest.iter().map(|byte| format!("{byte:02x}")).collect()
}

pub fn normalize_browser_url(raw: &str) -> String {
    let trimmed = raw.trim();
    let Some((scheme, rest)) = trimmed.split_once("://") else {
        return trimmed.to_string();
    };
    let scheme = scheme.to_ascii_lowercase();
    let (authority, path) = match rest.find(['/', '?', '#']) {
        Some(index) => (&rest[..index], &rest[index..]),
        None => (rest, ""),
    };
    let path = if path.is_empty() && matches!(scheme.as_str(), "http" | "https") {
        "/"
    } else {
        path
    };
    format!("{scheme}://{}{path}", authority.to_ascii_lowercase())
}

#[cfg(test)]
mod tests {
    use super::normalize_browser_url;

    #[test]
    fn empty_http_path_matches_root_slash() {
        assert_eq!(
            normalize_browser_url("https://example.com"),
            normalize_browser_url("https://example.com/")
        );
        assert_ne!(
            normalize_browser_url("https://example.com/docs"),
            normalize_browser_url("https://example.com/")
        );
    }
}
