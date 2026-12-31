use crate::cancel::ExecutionCancel;
use async_trait::async_trait;
use serde_json::Value;
use thiserror::Error;

/// İptal sözleşmesi. Token kontrol etmeyen handler Uncancellable bildirmek zorundadır.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CancellationSupport {
    /// Handler `ExecutionCancel` değerini gözlemler ve iptalde yeni yan etki başlatmaz.
    Cooperative,
    /// Handler iptal edilemez. İptal isteği gelse bile sonuç Cancelled diye raporlanmaz.
    Uncancellable,
}

#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum HandlerError {
    #[error("{0}")]
    Failed(String),
    #[error("handler iptali gözlemledi")]
    Cancelled,
    #[error("handler zaman aşımına uğradı")]
    TimedOut,
    #[error("{0}")]
    Uncertain(String),
}

#[derive(Debug, Clone)]
pub struct HandlerContext {
    pub execution_id: String,
    pub task_id: String,
    pub tool_id: String,
    pub call_id: Option<String>,
    pub arguments: Value,
    pub cancel: ExecutionCancel,
}

#[async_trait]
pub trait ToolHandler: Send + Sync {
    fn cancellation_support(&self) -> CancellationSupport;

    async fn run(&self, ctx: HandlerContext) -> Result<Value, HandlerError>;
}
