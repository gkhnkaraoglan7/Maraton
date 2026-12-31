//! Bağımsız doğrulama arayüzü. Modelin tamamlandı demesi başarı sayılmaz.

use serde::{Deserialize, Serialize};
use thiserror::Error;

#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum VerificationError {
    #[error("doğrulama motoru henüz çalışmıyor")]
    NotImplemented,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VerificationRequest {
    pub task_id: String,
    pub expected_result: String,
    pub actual_result: String,
    pub evidence_ids: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VerificationResult {
    pub status: String,
    pub evidence_sufficient: bool,
}

pub trait Verifier {
    fn verify(
        &self,
        request: &VerificationRequest,
    ) -> Result<VerificationResult, VerificationError>;
}

pub struct UnimplementedVerifier;

impl Verifier for UnimplementedVerifier {
    fn verify(
        &self,
        _request: &VerificationRequest,
    ) -> Result<VerificationResult, VerificationError> {
        Err(VerificationError::NotImplemented)
    }
}
