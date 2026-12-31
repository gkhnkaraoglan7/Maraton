use crate::error::VerificationError;
use crate::hash::sha256_hex;
use crate::provenance::EvidenceProvenance;
use crate::types::{Evidence, EvidenceType};
use maraton_tools::{
    is_browser_observation_tool, read_file_bytes, redact_secrets, validate_stored_browser_url,
    BrowserExecutionReceipt, CommandExecutionReceipt, ProjectScope, BROWSER_CONTENT_LIMIT,
};
use serde_json::json;
use std::path::{Component, Path, PathBuf};

pub const FILE_EVIDENCE_BYTE_LIMIT: usize = 8 * 1024 * 1024;

pub trait EvidenceCollector {
    fn collector_id(&self) -> &'static str;
    fn live_collection_supported(&self) -> bool;
}

pub struct FileEvidenceCollector {
    scope: ProjectScope,
}

impl FileEvidenceCollector {
    pub fn new(scope_root: PathBuf) -> Self {
        Self::open(scope_root).expect("file evidence scope açılamadı")
    }

    pub fn open(scope_root: impl AsRef<Path>) -> Result<Self, VerificationError> {
        let scope = ProjectScope::new(scope_root.as_ref()).map_err(map_scope_error)?;
        Ok(Self { scope })
    }

    pub fn scope_root(&self) -> &Path {
        self.scope.root()
    }

    pub fn collect(
        &self,
        task_id: &str,
        relative_path: &str,
    ) -> Result<Evidence, VerificationError> {
        let bytes = self.read_opened_bytes(relative_path)?;
        let normalized = normalize_relative_path(relative_path);
        let (content, content_ref) = match String::from_utf8(bytes.clone()) {
            Ok(text) => (Some(text), None),
            Err(_) => (None, Some(normalized.clone())),
        };
        let mut evidence = Evidence::issue(
            task_id,
            EvidenceType::File,
            normalized.clone(),
            self.collector_id(),
            content.clone().unwrap_or_default(),
            EvidenceProvenance::FileCollector,
        );
        evidence.content = content;
        evidence.content_ref = content_ref;
        evidence.content_hash = sha256_hex(&bytes);
        evidence.metadata = json!({
            "size_bytes": bytes.len(),
            "relative_path": normalized,
            "scope_root": self.scope.root().to_string_lossy(),
            "readable": true,
        });
        Ok(evidence)
    }

    pub fn read_relative_bytes(&self, relative_path: &str) -> Result<Vec<u8>, VerificationError> {
        self.read_opened_bytes(relative_path)
    }

    fn read_opened_bytes(&self, relative_path: &str) -> Result<Vec<u8>, VerificationError> {
        let _ = resolve_in_scope(self.scope.root(), relative_path)?;
        #[cfg(test)]
        run_collect_hook(CollectHook::BeforeOpen);
        let (mut file, _opened, stat) = self
            .scope
            .open_regular_file(relative_path)
            .map_err(map_scope_error)?;
        if stat.size as usize > FILE_EVIDENCE_BYTE_LIMIT {
            return Err(VerificationError::Invalid(
                "dosya boyutu sınırı aşıldı".into(),
            ));
        }
        #[cfg(test)]
        run_collect_hook(CollectHook::AfterOpen);
        let bytes =
            read_file_bytes(&mut file, FILE_EVIDENCE_BYTE_LIMIT).map_err(VerificationError::Io)?;
        if bytes.len() > FILE_EVIDENCE_BYTE_LIMIT {
            return Err(VerificationError::Invalid(
                "dosya boyutu sınırı aşıldı".into(),
            ));
        }
        Ok(bytes)
    }
}

impl EvidenceCollector for FileEvidenceCollector {
    fn collector_id(&self) -> &'static str {
        "file-evidence-collector"
    }

    fn live_collection_supported(&self) -> bool {
        true
    }
}

pub struct CommandEvidenceCollector;

impl CommandEvidenceCollector {
    pub fn collect_live(&self) -> Result<Evidence, VerificationError> {
        Err(VerificationError::Rejected(
            "komut kanıtı yalnızca gerçek yürütme makbuzundan üretilebilir".into(),
        ))
    }

    pub fn collect_from_receipt(
        &self,
        receipt: &CommandExecutionReceipt,
    ) -> Result<Evidence, VerificationError> {
        if !receipt.audit_matched() || !receipt.handler_invoked() {
            return Err(VerificationError::Rejected(
                "audit kaydı olmadan komut kanıtı üretilemez".into(),
            ));
        }
        if receipt.task_id().trim().is_empty() || receipt.execution_id().trim().is_empty() {
            return Err(VerificationError::Invalid(
                "task_id ve execution_id zorunludur".into(),
            ));
        }
        let payload = command_payload(receipt);
        let content = serde_json::to_string(&payload)
            .map_err(|err| VerificationError::Invalid(err.to_string()))?;
        let mut evidence = Evidence::issue(
            receipt.task_id(),
            EvidenceType::CommandOutput,
            receipt.tool_id(),
            self.collector_id(),
            content,
            EvidenceProvenance::CommandCollector,
        );
        evidence.metadata = json!({
            "task_id": receipt.task_id(),
            "execution_id": receipt.execution_id(),
            "tool_id": receipt.tool_id(),
            "executable": receipt.executable(),
            "resolved_path": receipt.resolved_path(),
            "argv_hash": receipt.argv_hash(),
            "exit_code": receipt.exit_code(),
            "stdout_hash": receipt.stdout_hash(),
            "stderr_hash": receipt.stderr_hash(),
            "stdout_truncated": receipt.stdout_truncated(),
            "stderr_truncated": receipt.stderr_truncated(),
            "output_complete": !receipt.stdout_truncated() && !receipt.stderr_truncated(),
            "started_at": receipt.started_at(),
            "finished_at": receipt.finished_at(),
            "timed_out": receipt.timed_out(),
            "cancelled": receipt.cancelled(),
            "termination": receipt.termination(),
            "execution_status": receipt.execution_status(),
            "execution_performed": receipt.execution_performed(),
            "handler_invoked": receipt.handler_invoked(),
            "audit_matched": receipt.audit_matched(),
        });
        Ok(evidence)
    }

    pub fn ingest_stored(
        &self,
        _task_id: &str,
        _source: &str,
        _payload: &str,
    ) -> Result<Evidence, VerificationError> {
        let _ = self.collector_id();
        Err(VerificationError::Rejected(
            "doğrulanmamış komut çıktısı güvenilir kanıt olarak kabul edilmez".into(),
        ))
    }
}

impl EvidenceCollector for CommandEvidenceCollector {
    fn collector_id(&self) -> &'static str {
        "command-evidence-collector"
    }

    fn live_collection_supported(&self) -> bool {
        true
    }
}

pub(crate) fn command_payload(receipt: &CommandExecutionReceipt) -> serde_json::Value {
    json!({
        "task_id": receipt.task_id(),
        "execution_id": receipt.execution_id(),
        "tool_id": receipt.tool_id(),
        "executable": receipt.executable(),
        "resolved_path": receipt.resolved_path(),
        "argv_hash": receipt.argv_hash(),
        "exit_code": receipt.exit_code(),
        "stdout": receipt.stdout(),
        "stderr": receipt.stderr(),
        "stdout_hash": receipt.stdout_hash(),
        "stderr_hash": receipt.stderr_hash(),
        "stdout_truncated": receipt.stdout_truncated(),
        "stderr_truncated": receipt.stderr_truncated(),
        "output_complete": !receipt.stdout_truncated() && !receipt.stderr_truncated(),
        "started_at": receipt.started_at(),
        "finished_at": receipt.finished_at(),
        "timed_out": receipt.timed_out(),
        "cancelled": receipt.cancelled(),
        "termination": receipt.termination(),
        "execution_status": receipt.execution_status(),
        "execution_performed": receipt.execution_performed(),
        "handler_invoked": receipt.handler_invoked(),
    })
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BrowserEvidenceModel {
    pub url: Option<String>,
    pub page_text: Option<String>,
    pub dom_snapshot: Option<String>,
    pub accessibility_tree: Option<String>,
    pub screenshot_ref: Option<String>,
}

pub struct BrowserEvidenceCollector;

impl BrowserEvidenceCollector {
    pub fn collect_live(&self) -> Result<Evidence, VerificationError> {
        Err(VerificationError::Rejected(
            "browser kanıtı yalnızca gerçek Browser Runtime makbuzundan üretilebilir".into(),
        ))
    }

    pub fn collect_from_receipt(
        &self,
        receipt: &BrowserExecutionReceipt,
    ) -> Result<Evidence, VerificationError> {
        if !receipt.audit_matched() || !receipt.handler_invoked() {
            return Err(VerificationError::Rejected(
                "audit kaydı olmadan browser kanıtı üretilemez".into(),
            ));
        }
        if !is_browser_observation_tool(receipt.tool_id()) {
            return Err(VerificationError::Rejected(
                "browser kanıtı yalnızca gerçek sayfa gözleminden üretilebilir".into(),
            ));
        }
        if receipt.task_id().trim().is_empty() || receipt.execution_id().trim().is_empty() {
            return Err(VerificationError::Invalid(
                "task_id ve execution_id zorunludur".into(),
            ));
        }
        if receipt.session_id_hash().len() != 64 {
            return Err(VerificationError::Rejected(
                "browser oturum kimliği geçersiz".into(),
            ));
        }
        validate_stored_browser_url(receipt.url()).map_err(VerificationError::Security)?;
        if receipt.content().len() > BROWSER_CONTENT_LIMIT && !receipt.content_truncated() {
            return Err(VerificationError::Invalid(
                "browser içerik boyutu sınırı aşıldı".into(),
            ));
        }
        let payload = browser_payload(receipt);
        let content = serde_json::to_string(&payload)
            .map_err(|err| VerificationError::Invalid(err.to_string()))?;
        let mut evidence = Evidence::issue(
            receipt.task_id(),
            EvidenceType::BrowserSnapshot,
            receipt.tool_id(),
            self.collector_id(),
            content,
            EvidenceProvenance::BrowserCollector,
        );
        evidence.collected_at = receipt.observed_at().to_string();
        evidence.metadata = json!({
            "task_id": receipt.task_id(),
            "execution_id": receipt.execution_id(),
            "tool_id": receipt.tool_id(),
            "session_id_hash": receipt.session_id_hash(),
            "url": receipt.url(),
            "title": receipt.title(),
            "content_hash": receipt.content_hash(),
            "visible_text_hash": receipt.visible_text_hash(),
            "dom_hash": receipt.dom_hash(),
            "content_truncated": receipt.content_truncated(),
            "content_complete": !receipt.content_truncated(),
            "observed_at": receipt.observed_at(),
            "timed_out": receipt.timed_out(),
            "cancelled": receipt.cancelled(),
            "execution_status": receipt.execution_status(),
            "handler_invoked": receipt.handler_invoked(),
            "audit_matched": receipt.audit_matched(),
            "untrusted": true,
        });
        Ok(evidence)
    }

    pub fn ingest_stored(
        &self,
        _task_id: &str,
        _source: &str,
        _payload: &str,
    ) -> Result<Evidence, VerificationError> {
        let _ = self.collector_id();
        Err(VerificationError::Rejected(
            "doğrulanmamış browser çıktısı güvenilir kanıt olarak kabul edilmez".into(),
        ))
    }
}

impl EvidenceCollector for BrowserEvidenceCollector {
    fn collector_id(&self) -> &'static str {
        "browser-evidence-collector"
    }

    fn live_collection_supported(&self) -> bool {
        true
    }
}

pub(crate) fn browser_payload(receipt: &BrowserExecutionReceipt) -> serde_json::Value {
    json!({
        "task_id": receipt.task_id(),
        "execution_id": receipt.execution_id(),
        "tool_id": receipt.tool_id(),
        "session_id_hash": receipt.session_id_hash(),
        "url": redact_secrets(receipt.url()),
        "title": redact_secrets(receipt.title()),
        "content": redact_secrets(receipt.content()),
        "content_hash": crate::hash::sha256_hex(redact_secrets(receipt.content()).as_bytes()),
        "visible_text_hash": receipt.visible_text_hash(),
        "dom_hash": receipt.dom_hash(),
        "content_truncated": receipt.content_truncated(),
        "content_complete": !receipt.content_truncated(),
        "observed_at": receipt.observed_at(),
        "timed_out": receipt.timed_out(),
        "cancelled": receipt.cancelled(),
        "execution_status": receipt.execution_status(),
        "handler_invoked": receipt.handler_invoked(),
        "untrusted": true,
    })
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GuiEvidenceModel {
    pub screenshot_ref: Option<String>,
    pub window_state: Option<String>,
    pub ui_elements: Option<String>,
}

/// GUI gözlem collector Faz 8 doğrulama çekirdeğidir.
/// Mouse, klavye ve Computer Use Faz 12 `phase_12_dependency` olarak kalır.
pub const GUI_COLLECTOR_PHASE: &str = "phase_8_observation";
pub const GUI_CONTROL_PHASE: &str = "phase_12_dependency";

pub struct GuiEvidenceCollector;

impl GuiEvidenceCollector {
    pub fn collect_live(&self) -> Result<Evidence, VerificationError> {
        Err(VerificationError::Rejected(
            "GUI kanıtı task_id bağlı canlı gözlem olmadan üretilemez".into(),
        ))
    }

    pub fn collect_from_observation(
        &self,
        task_id: &str,
        observation_id: &str,
        observation: &crate::gui::GuiObservation,
        screenshot_ref: &str,
    ) -> Result<Evidence, VerificationError> {
        if task_id.trim().is_empty() || observation_id.trim().is_empty() {
            return Err(VerificationError::Invalid(
                "task_id ve observation_id zorunludur".into(),
            ));
        }
        crate::gui::validate_observation(observation)?;
        let screenshot_hash = sha256_hex(&observation.screenshot_png);
        let payload = gui_payload(
            task_id,
            observation_id,
            observation,
            screenshot_ref,
            &screenshot_hash,
        );
        let content = serde_json::to_string(&payload)
            .map_err(|err| VerificationError::Invalid(err.to_string()))?;
        let mut evidence = Evidence::issue(
            task_id,
            EvidenceType::GuiState,
            format!("gui:session:{}", observation.session_id_hash),
            self.collector_id(),
            content,
            EvidenceProvenance::GuiCollector,
        );
        evidence.collected_at = observation.collected_at.clone();
        evidence.content_ref = Some(screenshot_ref.to_string());
        evidence.metadata = json!({
            "task_id": task_id,
            "observation_id": observation_id,
            "session_id_hash": observation.session_id_hash,
            "focused_window": observation.focused_window,
            "windows": observation.windows,
            "screenshot_ref": screenshot_ref,
            "screenshot_hash": screenshot_hash,
            "collected_at": observation.collected_at,
            "untrusted": true,
        });
        Ok(evidence)
    }

    pub fn ingest_stored(
        &self,
        _task_id: &str,
        _source: &str,
        _payload: &str,
    ) -> Result<Evidence, VerificationError> {
        Err(VerificationError::Rejected(
            "doğrulanmamış GUI çıktısı güvenilir kanıt olarak kabul edilmez".into(),
        ))
    }
}

impl EvidenceCollector for GuiEvidenceCollector {
    fn collector_id(&self) -> &'static str {
        "gui-evidence-collector"
    }

    fn live_collection_supported(&self) -> bool {
        crate::gui::gui_session_available()
    }
}

pub(crate) fn gui_payload(
    task_id: &str,
    observation_id: &str,
    observation: &crate::gui::GuiObservation,
    screenshot_ref: &str,
    screenshot_hash: &str,
) -> serde_json::Value {
    json!({
        "task_id": task_id,
        "observation_id": observation_id,
        "session_id_hash": observation.session_id_hash,
        "focused_window": observation.focused_window,
        "windows": observation.windows,
        "ui_elements": observation.ui_elements,
        "screenshot_ref": screenshot_ref,
        "screenshot_hash": screenshot_hash,
        "collected_at": observation.collected_at,
        "untrusted": true,
    })
}

pub fn resolve_in_scope(
    scope_root: &Path,
    relative_path: &str,
) -> Result<PathBuf, VerificationError> {
    if relative_path.trim().is_empty() {
        return Err(VerificationError::Security("dosya yolu boş olamaz".into()));
    }
    let candidate = Path::new(relative_path);
    if candidate.is_absolute() {
        return Err(VerificationError::Security(
            "mutlak dosya yolu reddedildi".into(),
        ));
    }
    if candidate
        .components()
        .any(|item| matches!(item, Component::ParentDir))
    {
        return Err(VerificationError::Security(
            "path traversal reddedildi".into(),
        ));
    }
    let mut walked = scope_root.to_path_buf();
    for component in candidate.components() {
        if let Component::Normal(name) = component {
            walked.push(name);
            if walked
                .symlink_metadata()
                .map(|meta| meta.file_type().is_symlink())
                .unwrap_or(false)
            {
                return Err(VerificationError::Security("symlink reddedildi".into()));
            }
        }
    }
    let joined = scope_root.join(candidate);
    let scope = scope_root
        .canonicalize()
        .unwrap_or_else(|_| scope_root.to_path_buf());
    if joined.exists() {
        let canonical = joined
            .canonicalize()
            .map_err(|err| VerificationError::Io(err.to_string()))?;
        if !canonical.starts_with(&scope) {
            return Err(VerificationError::Security(
                "yetkisiz dizin erişimi reddedildi".into(),
            ));
        }
        return Ok(canonical);
    }
    if !joined.starts_with(scope_root) {
        return Err(VerificationError::Security(
            "yetkisiz dizin erişimi reddedildi".into(),
        ));
    }
    Ok(joined)
}

pub(crate) fn normalize_relative_path(relative_path: &str) -> String {
    relative_path.replace('\\', "/")
}

pub(crate) fn evidence_relative_path(evidence: &Evidence) -> Option<String> {
    evidence
        .metadata
        .get("relative_path")
        .and_then(|value| value.as_str())
        .map(normalize_relative_path)
        .or_else(|| {
            evidence
                .source
                .strip_prefix("workspace/")
                .map(normalize_relative_path)
        })
        .or_else(|| {
            if evidence.source.contains('/') || !evidence.source.is_empty() {
                Some(normalize_relative_path(&evidence.source))
            } else {
                None
            }
        })
}

fn map_scope_error(reason: String) -> VerificationError {
    match reason.as_str() {
        "path_not_found" => VerificationError::Invalid("dosya bulunamadı".into()),
        "not_a_file" | "not_a_directory" => {
            VerificationError::Io("dosya yerine dizin veya özel dosya okunamaz".into())
        }
        "symlink_escape" => VerificationError::Security("symlink reddedildi".into()),
        "mount_crossing" => VerificationError::Security("nested mount geçişi reddedildi".into()),
        "hardlink_rejected" => VerificationError::Security("hardlink reddedildi".into()),
        "path_traversal" => VerificationError::Security("path traversal reddedildi".into()),
        "path_outside_project" | "invalid_path" => {
            VerificationError::Security("yetkisiz dizin erişimi reddedildi".into())
        }
        "openat2_unavailable" | "linux_dirfd_required" | "directory_handle_invalid" => {
            VerificationError::Security(reason)
        }
        other => VerificationError::Security(other.to_string()),
    }
}

#[cfg(test)]
#[derive(Clone, Copy)]
enum CollectHook {
    BeforeOpen,
    AfterOpen,
}

#[cfg(test)]
thread_local! {
    static BEFORE_OPEN_HOOK: std::cell::RefCell<Option<Box<dyn FnMut()>>> =
        std::cell::RefCell::new(None);
    static AFTER_OPEN_HOOK: std::cell::RefCell<Option<Box<dyn FnMut()>>> =
        std::cell::RefCell::new(None);
}

#[cfg(test)]
fn run_collect_hook(kind: CollectHook) {
    match kind {
        CollectHook::BeforeOpen => BEFORE_OPEN_HOOK.with(|hook| {
            if let Some(callback) = hook.borrow_mut().as_mut() {
                callback();
            }
        }),
        CollectHook::AfterOpen => AFTER_OPEN_HOOK.with(|hook| {
            if let Some(callback) = hook.borrow_mut().as_mut() {
                callback();
            }
        }),
    }
}

#[cfg(test)]
fn set_before_open_hook(hook: impl FnMut() + 'static) {
    BEFORE_OPEN_HOOK.with(|slot| *slot.borrow_mut() = Some(Box::new(hook)));
}

#[cfg(test)]
fn set_after_open_hook(hook: impl FnMut() + 'static) {
    AFTER_OPEN_HOOK.with(|slot| *slot.borrow_mut() = Some(Box::new(hook)));
}

#[cfg(test)]
fn clear_collect_hooks() {
    BEFORE_OPEN_HOOK.with(|slot| *slot.borrow_mut() = None);
    AFTER_OPEN_HOOK.with(|slot| *slot.borrow_mut() = None);
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::io::Write;
    use std::os::unix::fs::symlink;
    use std::path::PathBuf;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temp_root(name: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!(
            "maraton-collector-{name}-{}",
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(&root).unwrap();
        root
    }

    struct HookGuard;

    impl Drop for HookGuard {
        fn drop(&mut self) {
            clear_collect_hooks();
        }
    }

    #[test]
    fn regular_file_collect_succeeds() {
        let _guard = HookGuard;
        let root = temp_root("regular");
        fs::write(root.join("note.txt"), "içerik").unwrap();
        let collector = FileEvidenceCollector::new(root);
        let evidence = collector.collect("task-1", "note.txt").unwrap();
        assert_eq!(evidence.content.as_deref(), Some("içerik"));
        assert_eq!(evidence.content_hash, sha256_hex("içerik".as_bytes()));
    }

    #[test]
    fn direct_symlink_is_rejected() {
        let _guard = HookGuard;
        let root = temp_root("symlink");
        let outside = temp_root("symlink-out");
        fs::write(outside.join("secret.txt"), "dışarı").unwrap();
        symlink(outside.join("secret.txt"), root.join("link.txt")).unwrap();
        let collector = FileEvidenceCollector::new(root);
        let err = collector.collect("task-1", "link.txt").unwrap_err();
        assert!(
            err.to_string().contains("symlink") || err.to_string().contains("reddedildi"),
            "{err}"
        );
    }

    #[test]
    fn nested_directory_symlink_is_rejected() {
        let _guard = HookGuard;
        let root = temp_root("nested");
        let outside = temp_root("nested-out");
        fs::write(outside.join("secret.txt"), "dışarı").unwrap();
        fs::create_dir(root.join("inner")).unwrap();
        symlink(&outside, root.join("inner").join("link")).unwrap();
        let collector = FileEvidenceCollector::new(root);
        assert!(collector
            .collect("task-1", "inner/link/secret.txt")
            .is_err());
    }

    #[test]
    fn file_replaced_with_symlink_before_open_does_not_read_outside() {
        let _guard = HookGuard;
        let root = temp_root("race-file");
        let outside = temp_root("race-file-out");
        fs::write(root.join("note.txt"), "içeride").unwrap();
        fs::write(outside.join("secret.txt"), "dışarı-sır").unwrap();
        let target = root.join("note.txt");
        let secret = outside.join("secret.txt");
        set_before_open_hook(move || {
            let _ = fs::remove_file(&target);
            symlink(&secret, &target).unwrap();
        });
        let collector = FileEvidenceCollector::new(root);
        let result = collector.collect("task-1", "note.txt");
        assert!(
            result.is_err(),
            "açılış öncesi symlink değişimi reddedilmeli"
        );
        if let Ok(evidence) = result {
            assert_ne!(evidence.content.as_deref(), Some("dışarı-sır"));
        }
        assert_eq!(
            fs::read_to_string(outside.join("secret.txt")).unwrap(),
            "dışarı-sır"
        );
    }

    #[test]
    fn parent_replaced_with_symlink_before_open_does_not_read_outside() {
        let _guard = HookGuard;
        let root = temp_root("race-dir");
        let outside = temp_root("race-dir-out");
        fs::create_dir(root.join("inner")).unwrap();
        fs::write(root.join("inner").join("note.txt"), "içeride").unwrap();
        fs::write(outside.join("note.txt"), "dışarı-sır").unwrap();
        let inner = root.join("inner");
        let outside_clone = outside.clone();
        set_before_open_hook(move || {
            fs::remove_dir_all(&inner).unwrap();
            symlink(&outside_clone, &inner).unwrap();
        });
        let collector = FileEvidenceCollector::new(root);
        let result = collector.collect("task-1", "inner/note.txt");
        assert!(
            result.is_err(),
            "üst dizin symlink değişimi reddedilmeli: {result:?}"
        );
        if let Ok(evidence) = result {
            assert_ne!(evidence.content.as_deref(), Some("dışarı-sır"));
        }
    }

    #[test]
    fn magic_link_is_rejected() {
        let _guard = HookGuard;
        let root = temp_root("magic");
        fs::write(root.join("real.txt"), "içerik").unwrap();
        let file = fs::File::open(root.join("real.txt")).unwrap();
        let fd = std::os::fd::AsRawFd::as_raw_fd(&file);
        symlink(format!("/proc/self/fd/{fd}"), root.join("magic")).unwrap();
        let collector = FileEvidenceCollector::new(root);
        assert!(collector.collect("task-1", "magic").is_err());
        match FileEvidenceCollector::open("/proc/self") {
            Err(_) => {}
            Ok(proc_scope) => {
                let magic = proc_scope.collect("task-1", "cwd");
                assert!(magic.is_err(), "magic link çözümü reddedilmeli: {magic:?}");
            }
        }
    }

    #[test]
    fn nested_mount_crossing_is_rejected() {
        let _guard = HookGuard;
        use std::os::unix::fs::MetadataExt;
        let proc_dev = fs::metadata("/proc").unwrap().dev();
        let root_dev = fs::metadata("/").unwrap().dev();
        assert_ne!(
            proc_dev, root_dev,
            "nested mount testi için /proc ayrı filesystem olmalı"
        );
        let collector = FileEvidenceCollector::new(PathBuf::from("/"));
        let result = collector.collect("task-1", "proc/version");
        assert!(
            result.is_err(),
            "nested mount geçişi reddedilmeli: {result:?}"
        );
    }

    #[test]
    fn opened_descriptor_hash_survives_path_replacement() {
        let _guard = HookGuard;
        let root = temp_root("fd-hash");
        fs::write(root.join("note.txt"), "açılan-içerik").unwrap();
        let path = root.join("note.txt");
        set_after_open_hook(move || {
            let backup = path.with_extension("bak");
            fs::rename(&path, &backup).unwrap();
            fs::write(&path, "değiştirilmiş").unwrap();
        });
        let collector = FileEvidenceCollector::new(root);
        let evidence = collector.collect("task-1", "note.txt").unwrap();
        assert_eq!(evidence.content.as_deref(), Some("açılan-içerik"));
        assert_eq!(
            evidence.content_hash,
            sha256_hex("açılan-içerik".as_bytes())
        );
        assert_ne!(
            evidence.content_hash,
            sha256_hex("değiştirilmiş".as_bytes())
        );
    }

    #[test]
    fn directory_and_special_files_are_rejected() {
        let _guard = HookGuard;
        let root = temp_root("special");
        fs::create_dir(root.join("dir")).unwrap();
        let fifo = root.join("pipe");
        let status = std::process::Command::new("mkfifo")
            .arg(&fifo)
            .status()
            .unwrap();
        assert!(status.success(), "fifo oluşturulamadı");
        let collector = FileEvidenceCollector::new(root);
        assert!(collector.collect("task-1", "dir").is_err());
        let collector = std::sync::Arc::new(collector);
        let worker = std::sync::Arc::clone(&collector);
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let _ = tx.send(worker.collect("task-1", "pipe"));
        });
        let fifo_result = rx
            .recv_timeout(std::time::Duration::from_secs(2))
            .expect("özel dosya açılışı zaman aşımına uğramamalı");
        assert!(fifo_result.is_err());
    }

    #[test]
    fn hash_comes_from_opened_file_bytes() {
        let _guard = HookGuard;
        let root = temp_root("hash-bytes");
        let mut file = fs::File::create(root.join("blob.bin")).unwrap();
        file.write_all(&[0xff, 0x00, 0xfe]).unwrap();
        drop(file);
        let collector = FileEvidenceCollector::new(root.clone());
        let evidence = collector.collect("task-1", "blob.bin").unwrap();
        let disk = fs::read(root.join("blob.bin")).unwrap();
        assert_eq!(evidence.content_hash, sha256_hex(&disk));
        assert_eq!(evidence.content_ref.as_deref(), Some("blob.bin"));
    }

    #[test]
    fn source_and_relative_path_match_project_scope() {
        let _guard = HookGuard;
        let root = temp_root("source");
        fs::create_dir(root.join("nested")).unwrap();
        fs::write(root.join("nested").join("note.txt"), "içerik").unwrap();
        let collector = FileEvidenceCollector::new(root.clone());
        let evidence = collector.collect("task-1", "nested/note.txt").unwrap();
        assert_eq!(
            evidence
                .metadata
                .get("relative_path")
                .and_then(|v| v.as_str()),
            Some("nested/note.txt")
        );
        assert_eq!(evidence.source, "nested/note.txt");
        assert!(!evidence.source.starts_with("workspace/"));
        let scope_root = evidence
            .metadata
            .get("scope_root")
            .and_then(|v| v.as_str())
            .unwrap();
        assert_eq!(PathBuf::from(scope_root), root.canonicalize().unwrap());
    }

    #[test]
    fn exact_limit_file_collects_full_hash() {
        let _guard = HookGuard;
        let root = temp_root("exact-limit");
        let payload = vec![3u8; 64];
        fs::write(root.join("exact.bin"), &payload).unwrap();
        let collector = FileEvidenceCollector::new(root);
        let evidence = collector.collect("task-1", "exact.bin").unwrap();
        assert_eq!(evidence.content_hash, sha256_hex(&payload));
        assert_eq!(
            evidence
                .metadata
                .get("size_bytes")
                .and_then(|value| value.as_u64()),
            Some(payload.len() as u64)
        );
    }

    #[test]
    fn collector_hash_matches_all_file_bytes() {
        let _guard = HookGuard;
        let root = temp_root("full-hash");
        let payload: Vec<u8> = (0..12_000).map(|i| (i % 199) as u8).collect();
        fs::write(root.join("full.bin"), &payload).unwrap();
        let collector = FileEvidenceCollector::new(root.clone());
        let evidence = collector.collect("task-1", "full.bin").unwrap();
        let disk = fs::read(root.join("full.bin")).unwrap();
        assert_eq!(disk, payload);
        assert_eq!(evidence.content_hash, sha256_hex(&disk));
        assert_eq!(evidence.content_hash, sha256_hex(&payload));
    }

    #[test]
    fn oversized_file_is_rejected() {
        let _guard = HookGuard;
        let root = temp_root("oversize");
        let path = root.join("big.bin");
        let file = fs::File::create(&path).unwrap();
        file.set_len((FILE_EVIDENCE_BYTE_LIMIT as u64) + 1).unwrap();
        drop(file);
        let collector = FileEvidenceCollector::new(root);
        let err = collector.collect("task-1", "big.bin").unwrap_err();
        assert!(err.to_string().contains("boyut"), "{err}");
    }

    #[test]
    fn production_collector_has_no_unsafe_read_fallback() {
        let source = include_str!("collectors.rs");
        let production = source.split("mod tests").next().unwrap();
        assert!(!production.contains("fs::read("));
        assert!(!production.contains("fs::read_to_string("));
        assert!(production.contains("open_regular_file"));
        assert!(production.contains("openat2") || production.contains("ProjectScope"));
    }
}
