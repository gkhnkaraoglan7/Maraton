use crate::error::ModelError;
use crate::types::ChatMessage;
use serde_json::Value;

/// Token sayımı yaklaşıktır. Gerçek tokenizer yoktur; tahmin llama.cpp sayısından sapabilir.
pub const TOKEN_ESTIMATE_KIND: &str = "approximate";
pub const TOKEN_SERVER_KIND: &str = "server_tokenizer";
pub const CONTEXT_SAFETY_MARGIN: usize = 256;
pub const TOOL_CONTEXT_CHAR_LIMIT: usize = 3600;

pub fn clip_tool_context(text: &str) -> String {
    let count = text.chars().count();
    if count <= TOOL_CONTEXT_CHAR_LIMIT {
        return text.to_string();
    }
    let clipped: String = text.chars().take(TOOL_CONTEXT_CHAR_LIMIT).collect();
    format!("{clipped}\n[araç çıktısı bağlam bütçesi için kısaltıldı]")
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TokenCountKind {
    Approximate,
}

pub fn estimate_tokens_approximate(text: &str) -> usize {
    // Gerçek tokenizer yoktur. Kelime sayısı ile karakter/3 muhafazakâr üst sınır birlikte kullanılır.
    let mut words = 0usize;
    let mut in_word = false;
    for ch in text.chars() {
        if ch.is_alphanumeric() || ch == '_' {
            if !in_word {
                words += 1;
                in_word = true;
            }
        } else {
            in_word = false;
            if !ch.is_whitespace() {
                words += 1;
            }
        }
    }
    let packed = text.chars().count().div_ceil(3);
    words.max(packed)
}

pub fn estimate_tool_catalog_tokens(tools: &[Value]) -> usize {
    if tools.is_empty() {
        return 0;
    }
    let encoded = serde_json::to_string(tools).unwrap_or_default();
    estimate_tokens_approximate(&encoded)
}

pub fn estimate_messages_tokens(messages: &[ChatMessage]) -> usize {
    messages
        .iter()
        .map(|item| {
            let mut total = estimate_tokens_approximate(&item.role)
                + estimate_tokens_approximate(&item.content);
            if let Some(call_id) = &item.tool_call_id {
                total += estimate_tokens_approximate(call_id);
            }
            if let Some(name) = &item.name {
                total += estimate_tokens_approximate(name);
            }
            for call in &item.tool_calls {
                total += estimate_tokens_approximate(&call.call_id);
                total += estimate_tokens_approximate(&call.tool_id);
                total += estimate_tokens_approximate(&call.arguments.to_string());
            }
            total
        })
        .sum()
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RequestBudget {
    pub kind: TokenCountKind,
    pub message_tokens: usize,
    pub tool_tokens: usize,
    pub output_reserve: usize,
    pub safety_margin: usize,
    pub total: usize,
    pub limit: usize,
}

impl RequestBudget {
    pub fn fits(&self) -> bool {
        self.total <= self.limit
    }
}

pub fn measure_request_budget(
    messages: &[ChatMessage],
    tools: &[Value],
    output_reserve: usize,
    limit: usize,
) -> RequestBudget {
    let message_tokens = estimate_messages_tokens(messages);
    let tool_tokens = estimate_tool_catalog_tokens(tools);
    let total = message_tokens
        .saturating_add(tool_tokens)
        .saturating_add(output_reserve)
        .saturating_add(CONTEXT_SAFETY_MARGIN);
    RequestBudget {
        kind: TokenCountKind::Approximate,
        message_tokens,
        tool_tokens,
        output_reserve,
        safety_margin: CONTEXT_SAFETY_MARGIN,
        total,
        limit,
    }
}

pub trait HistoryCompactor {
    fn compact(&self, context: &ConversationContext) -> Result<ConversationContext, ModelError>;
}

#[derive(Debug, Clone, Default)]
pub struct DefaultHistoryCompactor;

impl HistoryCompactor for DefaultHistoryCompactor {
    fn compact(&self, context: &ConversationContext) -> Result<ConversationContext, ModelError> {
        let mut next = ConversationContext::new(context.budget());
        if let Some(system) = context.system() {
            next.set_system(system);
        }
        let messages = context.messages();
        let first_user = messages.iter().position(|item| item.role == "user");
        if let Some(index) = first_user {
            next.push_message(messages[index].clone());
        }
        let keep_from = messages.len().saturating_sub(6);
        for (index, message) in messages.iter().enumerate() {
            if message.role == "system" {
                continue;
            }
            if Some(index) == first_user {
                continue;
            }
            if index >= keep_from {
                let mut kept = message.clone();
                if kept.role == "tool" {
                    kept.content = clip_tool_context(&kept.content);
                }
                next.push_message(kept);
            }
        }
        if next.messages().len() <= 1 {
            return Err(ModelError::ContextOverflow);
        }
        Ok(next)
    }
}

#[derive(Debug, Clone)]
pub struct ConversationContext {
    budget: usize,
    system: Option<String>,
    messages: Vec<ChatMessage>,
}

impl ConversationContext {
    pub fn new(budget: usize) -> Self {
        Self {
            budget,
            system: None,
            messages: Vec::new(),
        }
    }

    pub fn budget(&self) -> usize {
        self.budget
    }

    pub fn token_count_kind(&self) -> TokenCountKind {
        TokenCountKind::Approximate
    }

    pub fn set_system(&mut self, content: impl Into<String>) {
        let content = content.into();
        self.system = Some(content.clone());
        self.messages.retain(|item| item.role != "system");
        self.messages.insert(0, ChatMessage::system(content));
    }

    pub fn system(&self) -> Option<&str> {
        self.system.as_deref()
    }

    pub fn push_user(&mut self, content: impl Into<String>) {
        self.messages.push(ChatMessage::user(content));
    }

    pub fn push_assistant(&mut self, content: impl Into<String>) {
        self.messages.push(ChatMessage::assistant(content));
    }

    pub fn push_assistant_tool_calls(
        &mut self,
        content: impl Into<String>,
        tool_calls: Vec<crate::types::ToolCallRequest>,
    ) {
        self.messages
            .push(ChatMessage::assistant_tool_calls(content, tool_calls));
    }

    pub fn push_tool(&mut self, call_id: &str, name: &str, content: &str) {
        self.messages
            .push(ChatMessage::tool(call_id, name, content));
    }

    pub fn push_message(&mut self, message: ChatMessage) {
        if message.role == "system" {
            self.set_system(message.content);
        } else {
            self.messages.push(message);
        }
    }

    pub fn messages(&self) -> &[ChatMessage] {
        &self.messages
    }

    pub fn clip_tool_outputs(&mut self) {
        for message in &mut self.messages {
            if message.role == "tool" {
                message.content = clip_tool_context(&message.content);
            }
        }
    }

    pub fn estimated_tokens(&self) -> usize {
        estimate_messages_tokens(&self.messages)
    }

    pub fn ensure_budget(
        &self,
        compactor: Option<&dyn HistoryCompactor>,
    ) -> Result<ConversationContext, ModelError> {
        self.ensure_request_budget(&[], 0, compactor)
    }

    pub fn ensure_request_budget(
        &self,
        tools: &[Value],
        output_reserve: usize,
        compactor: Option<&dyn HistoryCompactor>,
    ) -> Result<ConversationContext, ModelError> {
        let measured = measure_request_budget(&self.messages, tools, output_reserve, self.budget);
        if measured.fits() {
            return Ok(self.clone());
        }
        let Some(compactor) = compactor else {
            return Err(ModelError::ContextOverflow);
        };
        let compacted = compactor.compact(self)?;
        let after = measure_request_budget(
            compacted.messages(),
            tools,
            output_reserve,
            compacted.budget,
        );
        if !after.fits() {
            return Err(ModelError::ContextOverflow);
        }
        Ok(compacted)
    }
}
