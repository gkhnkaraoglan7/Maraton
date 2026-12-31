use thiserror::Error;

#[derive(Debug, Error)]
pub enum MemoryError {
    #[error("{0}")]
    Validation(String),
    #[error("{0}")]
    NotFound(String),
    #[error("{0}")]
    Storage(String),
    #[error("{0}")]
    Transfer(String),
}

pub type MemoryValidationError = MemoryError;
pub type MemoryNotFoundError = MemoryError;
pub type MemoryStorageError = MemoryError;
pub type MemoryTransferError = MemoryError;

impl MemoryError {
    pub fn validation(message: impl Into<String>) -> Self {
        Self::Validation(message.into())
    }
    pub fn not_found(message: impl Into<String>) -> Self {
        Self::NotFound(message.into())
    }
    pub fn storage(message: impl Into<String>) -> Self {
        Self::Storage(message.into())
    }
    pub fn transfer(message: impl Into<String>) -> Self {
        Self::Transfer(message.into())
    }
}
