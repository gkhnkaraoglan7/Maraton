use crate::cancel::CancellationToken;
use crate::error::ModelError;
use crate::types::{ChatRequest, ChatResponse, StreamEvent};
use async_trait::async_trait;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProviderStatus {
    pub kind: String,
    pub name: String,
    pub base_url: String,
    pub model: String,
    pub streaming: bool,
    pub tool_calling: bool,
}

#[async_trait]
pub trait ModelProvider: Send + Sync {
    fn status(&self) -> ProviderStatus;
    async fn chat(
        &self,
        request: &ChatRequest,
        cancellation: &CancellationToken,
    ) -> Result<ChatResponse, ModelError>;
    async fn chat_stream(
        &self,
        request: &ChatRequest,
        cancellation: &CancellationToken,
        on_event: &mut (dyn FnMut(StreamEvent) + Send),
    ) -> Result<ChatResponse, ModelError>;
    async fn health_check(&self, cancellation: &CancellationToken) -> Result<(), ModelError>;
    async fn verify_ready(&self, cancellation: &CancellationToken) -> Result<(), ModelError>;
    async fn server_context_limit(
        &self,
        _cancellation: &CancellationToken,
    ) -> Result<Option<u32>, ModelError> {
        Ok(None)
    }
    async fn count_prompt_tokens(
        &self,
        _request: &ChatRequest,
        _cancellation: &CancellationToken,
    ) -> Result<Option<usize>, ModelError> {
        Ok(None)
    }
}
