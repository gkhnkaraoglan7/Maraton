use crate::error::ModelError;
use crate::types::ChatMessage;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TokenCountKind {
    Approximate,
}

pub fn estimate_tokens_approximate(text: &str) -> usize {
    // Gerçek tokenizer yoktur. Bu sayı karakter sayısı değildir; yaklaşık kelime/noktalama sayısıdır.
    let mut count = 0usize;
    let mut in_word = false;
    for ch in text.chars() {
        if ch.is_alphanumeric() || ch == '_' {
            if !in_word {
                count += 1;
                in_word = true;
            }
        } else {
            in_word = false;
            if !ch.is_whitespace() {
                count += 1;
            }
        }
    }
    count
}

pub trait HistoryCompactor {
    fn compact(&self, context: &ConversationContext) -> Result<ConversationContext, ModelError>;
}

#[derive(Debug, Clone)]
pub struct ConversationContext {
    budget: usize,
    system: Option<String>,
    messages: Vec<ChatMessage>,
    // Bellek kayıtları burada tutulmaz. Konuşma geçmişi MemoryEngine kayıtlarından ayrıdır.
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

    pub fn estimated_tokens(&self) -> usize {
        self.messages
            .iter()
            .map(|item| estimate_tokens_approximate(&item.content))
            .sum()
    }

    pub fn ensure_budget(
        &self,
        compactor: Option<&dyn HistoryCompactor>,
    ) -> Result<ConversationContext, ModelError> {
        if self.estimated_tokens() <= self.budget {
            return Ok(self.clone());
        }
        let Some(compactor) = compactor else {
            return Err(ModelError::ContextOverflow);
        };
        let compacted = compactor.compact(self)?;
        if compacted.estimated_tokens() > compacted.budget {
            return Err(ModelError::ContextOverflow);
        }
        Ok(compacted)
    }
}
