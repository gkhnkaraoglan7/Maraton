use thiserror::Error;

#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum VerificationError {
    #[error("doğrulama motoru henüz çalışmıyor")]
    NotImplemented,
    #[error("{0}")]
    Invalid(String),
    #[error("{0}")]
    Rejected(String),
    #[error("{0}")]
    Storage(String),
    #[error("{0}")]
    Io(String),
    #[error("{0}")]
    Security(String),
}
