use crate::canonical::canonical_json;
use chrono::{DateTime, Utc};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
use thiserror::Error;

#[derive(Debug, Error, Clone, PartialEq, Eq)]
#[error("{0}")]
pub struct ApprovalError(pub String);

#[derive(Debug, Clone)]
pub struct Approval {
    pub tool_id: String,
    pub arguments_hash: String,
    pub issued_at: DateTime<Utc>,
    pub expires_at: DateTime<Utc>,
    pub approval_id: String,
    pub single_use: bool,
}

pub trait ApprovalProvider {
    fn get(&self, approval_id: &str) -> Option<Approval>;
    fn consume(&mut self, approval_id: &str);
    fn is_consumed(&self, approval_id: &str) -> Option<bool>;
}

#[derive(Debug, Default)]
pub struct DenyAllApprovalProvider;

impl ApprovalProvider for DenyAllApprovalProvider {
    fn get(&self, _approval_id: &str) -> Option<Approval> {
        None
    }

    fn consume(&mut self, _approval_id: &str) {}

    fn is_consumed(&self, _approval_id: &str) -> Option<bool> {
        None
    }
}

#[derive(Debug, Default)]
pub struct InMemoryApprovalProvider {
    approvals: HashMap<String, Approval>,
    consumed: HashSet<String>,
}

impl InMemoryApprovalProvider {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn issue(&mut self, approval: Approval) {
        self.approvals
            .insert(approval.approval_id.clone(), approval);
    }

    pub fn is_consumed_flag(&self, approval_id: &str) -> bool {
        self.consumed.contains(approval_id)
    }
}

impl ApprovalProvider for InMemoryApprovalProvider {
    fn get(&self, approval_id: &str) -> Option<Approval> {
        self.approvals.get(approval_id).cloned()
    }

    fn consume(&mut self, approval_id: &str) {
        self.consumed.insert(approval_id.to_string());
    }

    fn is_consumed(&self, approval_id: &str) -> Option<bool> {
        Some(self.consumed.contains(approval_id))
    }
}

pub fn hash_arguments(arguments: &Value) -> Result<String, ApprovalError> {
    let payload = canonical_json(arguments);
    let digest = Sha256::digest(payload.as_bytes());
    Ok(hex_encode(&digest))
}

pub fn verify_approval(
    provider: Option<&dyn ApprovalProvider>,
    approval_id: Option<&str>,
    tool_id: &str,
    arguments: &Value,
    now: Option<DateTime<Utc>>,
) -> Result<Approval, ApprovalError> {
    let Some(provider) = provider else {
        return Err(ApprovalError("onay sağlayıcısı yok".into()));
    };
    let Some(approval_id) = approval_id.filter(|value| !value.is_empty()) else {
        return Err(ApprovalError("onay kimliği yok".into()));
    };
    let Some(approval) = provider.get(approval_id) else {
        return Err(ApprovalError("onay bulunamadı".into()));
    };
    if approval.approval_id != approval_id {
        return Err(ApprovalError("onay kimliği uyuşmuyor".into()));
    }
    if approval.tool_id != tool_id {
        return Err(ApprovalError("onay başka bir araç için".into()));
    }
    let expected = hash_arguments(arguments)?;
    if approval.arguments_hash != expected {
        return Err(ApprovalError("onay argümanları uyuşmuyor".into()));
    }
    let current = now.unwrap_or_else(Utc::now);
    if approval.issued_at > current {
        return Err(ApprovalError("onay henüz geçerli değil".into()));
    }
    if current >= approval.expires_at {
        return Err(ApprovalError("onay süresi dolmuş".into()));
    }
    if approval.single_use {
        match provider.is_consumed(approval_id) {
            Some(true) => return Err(ApprovalError("onay daha önce kullanılmış".into())),
            Some(false) => {}
            None => {
                return Err(ApprovalError(
                    "tek kullanımlık onay durumu doğrulanamadı".into(),
                ))
            }
        }
    }
    Ok(approval)
}

fn hex_encode(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}
