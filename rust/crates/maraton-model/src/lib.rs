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
    clip_tool_context, clip_tool_context_limited, compact_history_keep, estimate_messages_tokens,
    estimate_tokens_approximate, estimate_tool_catalog_tokens, measure_request_budget,
    ConversationContext, DefaultHistoryCompactor, HistoryCompactor, RequestBudget, TokenCountKind,
    CONTEXT_SAFETY_MARGIN, TOKEN_ESTIMATE_KIND, TOKEN_SERVER_KIND, TOOL_CONTEXT_CHAR_LIMIT,
};
pub use error::ModelError;
pub use openai::OpenAiCompatibleClient;
pub use provider::{ModelProvider, ProviderStatus};
pub use qwen_xml::{apply_qwen_tool_calls, parse_qwen_xml_tool_calls};
pub use sse::{parse_chat_response, StreamAssembler};
pub use tools::{reject_unknown_parameters, validate_tool_call, ValidatedToolCall};
pub use types::{
    ChatMessage, ChatRequest, ChatResponse, StreamEvent, ToolCallRequest, ToolChoice, Usage,
};
