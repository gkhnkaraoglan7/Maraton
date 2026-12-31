use crate::cancel::CancellationToken;
use crate::error::ModelError;
use crate::provider::{ModelProvider, ProviderStatus};
use crate::types::{ChatRequest, ChatResponse, StreamEvent};
use async_trait::async_trait;

#[async_trait]
pub trait ModelClient: Send + Sync {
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
    fn cancel(&self, cancellation: &CancellationToken) {
        cancellation.cancel();
    }
    fn provider_status(&self) -> ProviderStatus;
}

#[async_trait]
impl<T: ModelProvider> ModelClient for T {
    async fn chat(
        &self,
        request: &ChatRequest,
        cancellation: &CancellationToken,
    ) -> Result<ChatResponse, ModelError> {
        ModelProvider::chat(self, request, cancellation).await
    }

    async fn chat_stream(
        &self,
        request: &ChatRequest,
        cancellation: &CancellationToken,
        on_event: &mut (dyn FnMut(StreamEvent) + Send),
    ) -> Result<ChatResponse, ModelError> {
        ModelProvider::chat_stream(self, request, cancellation, on_event).await
    }

    async fn health_check(&self, cancellation: &CancellationToken) -> Result<(), ModelError> {
        ModelProvider::health_check(self, cancellation).await
    }

    async fn verify_ready(&self, cancellation: &CancellationToken) -> Result<(), ModelError> {
        ModelProvider::verify_ready(self, cancellation).await
    }

    async fn server_context_limit(
        &self,
        cancellation: &CancellationToken,
    ) -> Result<Option<u32>, ModelError> {
        ModelProvider::server_context_limit(self, cancellation).await
    }

    async fn count_prompt_tokens(
        &self,
        request: &ChatRequest,
        cancellation: &CancellationToken,
    ) -> Result<Option<usize>, ModelError> {
        ModelProvider::count_prompt_tokens(self, request, cancellation).await
    }

    fn provider_status(&self) -> ProviderStatus {
        self.status()
    }
}

#[cfg(feature = "test-support")]
pub struct DisconnectedModelClient;

#[cfg(feature = "test-support")]
#[async_trait]
impl ModelProvider for DisconnectedModelClient {
    fn status(&self) -> ProviderStatus {
        ProviderStatus {
            kind: "disconnected".into(),
            name: "disconnected".into(),
            base_url: String::new(),
            model: String::new(),
            streaming: false,
            tool_calling: false,
        }
    }

    async fn chat(
        &self,
        request: &ChatRequest,
        cancellation: &CancellationToken,
    ) -> Result<ChatResponse, ModelError> {
        if cancellation.is_cancelled() {
            return Err(ModelError::Cancelled);
        }
        if request.timeout_ms == 0 {
            return Err(ModelError::Timeout);
        }
        Err(ModelError::NotConnected)
    }

    async fn chat_stream(
        &self,
        request: &ChatRequest,
        cancellation: &CancellationToken,
        _on_event: &mut (dyn FnMut(StreamEvent) + Send),
    ) -> Result<ChatResponse, ModelError> {
        ModelProvider::chat(self, request, cancellation).await
    }

    async fn health_check(&self, cancellation: &CancellationToken) -> Result<(), ModelError> {
        if cancellation.is_cancelled() {
            return Err(ModelError::Cancelled);
        }
        Err(ModelError::NotConnected)
    }

    async fn verify_ready(&self, cancellation: &CancellationToken) -> Result<(), ModelError> {
        ModelProvider::health_check(self, cancellation).await
    }
}
