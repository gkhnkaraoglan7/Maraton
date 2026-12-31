//! Model istemcisi. Sağlayıcıdan bağımsızdır. Araç çalıştırmaz.

mod cancel;
mod client;
mod config;
mod context;
mod error;
mod openai;
mod provider;
mod qwen_xml;
mod sse;
mod tools;
mod types;

pub use cancel::CancellationToken;
#[cfg(feature = "test-support")]
pub use client::DisconnectedModelClient;
pub use client::ModelClient;
pub use config::{default_models_path, load_model_config, ModelConfig};
pub use context::{
    estimate_tokens_approximate, ConversationContext, HistoryCompactor, TokenCountKind,
};
pub use error::ModelError;
pub use openai::OpenAiCompatibleClient;
pub use provider::{ModelProvider, ProviderStatus};
pub use qwen_xml::{apply_qwen_tool_calls, parse_qwen_xml_tool_calls};
pub use sse::parse_chat_response;
pub use tools::{reject_unknown_parameters, validate_tool_call, ValidatedToolCall};
pub use types::{
    ChatMessage, ChatRequest, ChatResponse, StreamEvent, ToolCallRequest, ToolChoice, Usage,
};
