use crate::error::VerificationError;
use crate::hash::sha256_hex;
use crate::provenance::EvidenceProvenance;
use crate::types::{Evidence, EvidenceType};
use serde_json::json;
use std::fs;
use std::path::{Component, Path, PathBuf};

pub trait EvidenceCollector {
    fn collector_id(&self) -> &'static str;
    fn live_collection_supported(&self) -> bool;
}

pub struct FileEvidenceCollector {
    scope_root: PathBuf,
}

impl FileEvidenceCollector {
    pub fn new(scope_root: PathBuf) -> Self {
        Self { scope_root }
    }

    pub fn scope_root(&self) -> &Path {
        &self.scope_root
    }

    pub fn collect(
        &self,
        task_id: &str,
        relative_path: &str,
    ) -> Result<Evidence, VerificationError> {
        let resolved = resolve_in_scope(&self.scope_root, relative_path)?;
        if !resolved.exists() {
            return Err(VerificationError::Invalid("dosya bulunamadı".into()));
        }
        if resolved.is_dir() {
            return Err(VerificationError::Io("dosya yerine dizin okunamaz".into()));
        }
        let bytes = fs::read(&resolved).map_err(|err| VerificationError::Io(err.to_string()))?;
        let (content, content_ref) = match String::from_utf8(bytes.clone()) {
            Ok(text) => (Some(text), None),
            Err(_) => (None, Some(relative_path.replace('\\', "/"))),
        };
        let mut evidence = Evidence::issue(
            task_id,
            EvidenceType::File,
            format!("workspace/{}", relative_path.replace('\\', "/")),
            self.collector_id(),
            content.clone().unwrap_or_default(),
            EvidenceProvenance::FileCollector,
        );
        evidence.content = content;
        evidence.content_ref = content_ref;
        evidence.content_hash = sha256_hex(&bytes);
        evidence.metadata = json!({
            "size_bytes": bytes.len(),
            "relative_path": relative_path.replace('\\', "/"),
            "readable": true,
        });
        Ok(evidence)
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
        Err(VerificationError::NotImplemented)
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
        "stored-command-evidence"
    }

    fn live_collection_supported(&self) -> bool {
        false
    }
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
        Err(VerificationError::NotImplemented)
    }
}

impl EvidenceCollector for BrowserEvidenceCollector {
    fn collector_id(&self) -> &'static str {
        "stored-browser-evidence"
    }

    fn live_collection_supported(&self) -> bool {
        false
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GuiEvidenceModel {
    pub screenshot_ref: Option<String>,
    pub window_state: Option<String>,
    pub ui_elements: Option<String>,
}

pub struct GuiEvidenceCollector;

impl GuiEvidenceCollector {
    pub fn collect_live(&self) -> Result<Evidence, VerificationError> {
        Err(VerificationError::NotImplemented)
    }
}

impl EvidenceCollector for GuiEvidenceCollector {
    fn collector_id(&self) -> &'static str {
        "stored-gui-evidence"
    }

    fn live_collection_supported(&self) -> bool {
        false
    }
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
