use thiserror::Error;

#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum CoreError {
    #[error("{0}")]
    Policy(String),
    #[error("{0}")]
    Memory(String),
    #[error("{0}")]
    Model(String),
    #[error("{0}")]
    Task(String),
    #[error("{0}")]
    Transition(String),
    #[error("{0}")]
    Verification(String),
    #[error("{0}")]
    Execution(String),
}
