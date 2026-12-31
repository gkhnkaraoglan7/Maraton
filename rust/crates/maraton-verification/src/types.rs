use crate::error::VerificationError;
use crate::hash::sha256_hex;
use crate::provenance::EvidenceProvenance;
use chrono::{SecondsFormat, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use uuid::Uuid;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum VerificationStatus {
    Verified,
    Failed,
    InsufficientEvidence,
    NotImplemented,
    Error,
}

impl VerificationStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Verified => "Verified",
            Self::Failed => "Failed",
            Self::InsufficientEvidence => "InsufficientEvidence",
            Self::NotImplemented => "NotImplemented",
            Self::Error => "Error",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum EvidenceType {
    File,
    CommandOutput,
    BrowserSnapshot,
    GuiState,
}

impl EvidenceType {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::File => "file",
            Self::CommandOutput => "command_output",
            Self::BrowserSnapshot => "browser_snapshot",
            Self::GuiState => "gui_state",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "file" => Some(Self::File),
            "command_output" => Some(Self::CommandOutput),
            "browser_snapshot" => Some(Self::BrowserSnapshot),
            "gui_state" => Some(Self::GuiState),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum IntegrityStatus {
    Intact,
    Tampered,
    Unknown,
}

impl IntegrityStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Intact => "intact",
            Self::Tampered => "tampered",
            Self::Unknown => "unknown",
        }
    }

    pub fn parse(value: &str) -> Self {
        match value {
            "intact" => Self::Intact,
            "tampered" => Self::Tampered,
            _ => Self::Unknown,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Evidence {
    pub evidence_id: String,
    pub task_id: String,
    pub evidence_type: EvidenceType,
    pub source: String,
    pub collected_at: String,
    pub content: Option<String>,
    pub content_ref: Option<String>,
    pub content_hash: String,
    pub metadata: Value,
    pub collector_id: String,
    pub integrity_status: IntegrityStatus,
    #[serde(skip, default)]
    pub(crate) provenance: EvidenceProvenance,
}

impl Evidence {
    pub(crate) fn issue(
        task_id: impl Into<String>,
        evidence_type: EvidenceType,
        source: impl Into<String>,
        collector_id: impl Into<String>,
        content: impl Into<String>,
        provenance: EvidenceProvenance,
    ) -> Self {
        let content = content.into();
        Self {
            evidence_id: format!("ev-{}", Uuid::new_v4().simple()),
            task_id: task_id.into(),
            evidence_type,
            source: source.into(),
            collected_at: now_rfc3339(),
            content_hash: sha256_hex(content.as_bytes()),
            content: Some(content),
            content_ref: None,
            metadata: json!({}),
            collector_id: collector_id.into(),
            integrity_status: IntegrityStatus::Intact,
            provenance,
        }
    }

    pub(crate) fn provenance(&self) -> EvidenceProvenance {
        self.provenance
    }

    pub(crate) fn provenance_matches_collector(&self) -> bool {
        self.provenance
            .expected_collector_id()
            .is_some_and(|expected| expected == self.collector_id)
    }

    pub fn payload_bytes(&self) -> Result<Vec<u8>, VerificationError> {
        if let Some(content) = &self.content {
            return Ok(content.as_bytes().to_vec());
        }
        Err(VerificationError::Invalid(
            "kanıt içeriği veya güvenli referans eksik".into(),
        ))
    }

    pub fn recompute_integrity(&self) -> IntegrityStatus {
        match self.payload_bytes() {
            Ok(bytes) if sha256_hex(&bytes) == self.content_hash => IntegrityStatus::Intact,
            Ok(_) => IntegrityStatus::Tampered,
            Err(_) => IntegrityStatus::Unknown,
        }
    }

    pub fn has_payload(&self) -> bool {
        self.content
            .as_deref()
            .is_some_and(|value| !value.is_empty())
            || self
                .content_ref
                .as_deref()
                .is_some_and(|value| !value.is_empty())
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum VerificationRule {
    FileHash {
        relative_path: String,
        expected_sha256: String,
        expected_content: Option<String>,
    },
    CommandOutput {
        expected_exit_code: i32,
        stdout_contains: Option<String>,
    },
    BrowserSnapshot {
        expected_url: String,
    },
    GuiState {
        expected_window: String,
    },
}

impl VerificationRule {
    pub fn required_evidence_type(&self) -> EvidenceType {
        match self {
            Self::FileHash { .. } => EvidenceType::File,
            Self::CommandOutput { .. } => EvidenceType::CommandOutput,
            Self::BrowserSnapshot { .. } => EvidenceType::BrowserSnapshot,
            Self::GuiState { .. } => EvidenceType::GuiState,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct VerificationRequest {
    pub task_id: String,
    pub expected_result: String,
    pub actual_result: String,
    pub evidence_ids: Vec<String>,
    #[serde(default)]
    pub rules: Vec<VerificationRule>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct VerificationResult {
    pub status: VerificationStatus,
    pub evidence_sufficient: bool,
    pub verified_success: bool,
    pub reason: String,
    pub evidence_ids: Vec<String>,
}

impl VerificationResult {
    pub fn new(
        status: VerificationStatus,
        reason: impl Into<String>,
        evidence_ids: Vec<String>,
    ) -> Self {
        let verified = status == VerificationStatus::Verified;
        Self {
            status,
            evidence_sufficient: verified,
            verified_success: verified,
            reason: reason.into(),
            evidence_ids,
        }
    }
}

pub fn trusted_collector(collector_id: &str) -> bool {
    matches!(
        collector_id,
        "file-evidence-collector"
            | "command-evidence-collector"
            | "browser-evidence-collector"
            | "gui-evidence-collector"
            | "stored-command-evidence"
            | "stored-browser-evidence"
            | "stored-gui-evidence"
    )
}

pub fn untrusted_source(source: &str) -> bool {
    let normalized = source.trim().to_ascii_lowercase();
    matches!(
        normalized.as_str(),
        "model" | "llm" | "assistant" | "self-report" | "model-self-report"
    ) || normalized.starts_with("model:")
        || normalized.starts_with("llm:")
}

pub fn now_rfc3339() -> String {
    Utc::now().to_rfc3339_opts(SecondsFormat::Millis, true)
}
