use serde::ser::SerializeStruct;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::Value;

#[derive(Debug, Clone, PartialEq)]
pub struct ChatMessage {
    pub role: String,
    pub content: String,
    pub tool_call_id: Option<String>,
    pub name: Option<String>,
    pub tool_calls: Vec<ToolCallRequest>,
}

impl ChatMessage {
    pub fn system(content: impl Into<String>) -> Self {
        Self::new("system", content)
    }
    pub fn user(content: impl Into<String>) -> Self {
        Self::new("user", content)
    }
    pub fn assistant(content: impl Into<String>) -> Self {
        Self::new("assistant", content)
    }
    pub fn assistant_tool_calls(
        content: impl Into<String>,
        tool_calls: Vec<ToolCallRequest>,
    ) -> Self {
        Self {
            role: "assistant".into(),
            content: content.into(),
            tool_call_id: None,
            name: None,
            tool_calls,
        }
    }
    pub fn tool(
        call_id: impl Into<String>,
        name: impl Into<String>,
        content: impl Into<String>,
    ) -> Self {
        Self {
            role: "tool".into(),
            content: content.into(),
            tool_call_id: Some(call_id.into()),
            name: Some(name.into()),
            tool_calls: Vec::new(),
        }
    }
    fn new(role: &str, content: impl Into<String>) -> Self {
        Self {
            role: role.into(),
            content: content.into(),
            tool_call_id: None,
            name: None,
            tool_calls: Vec::new(),
        }
    }
}

impl Serialize for ChatMessage {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        let mut field_count = 2;
        if self.tool_call_id.is_some() {
            field_count += 1;
        }
        if self.name.is_some() {
            field_count += 1;
        }
        if !self.tool_calls.is_empty() {
            field_count += 1;
        }
        let mut state = serializer.serialize_struct("ChatMessage", field_count)?;
        state.serialize_field("role", &self.role)?;
        state.serialize_field("content", &self.content)?;
        if let Some(tool_call_id) = &self.tool_call_id {
            state.serialize_field("tool_call_id", tool_call_id)?;
        }
        if let Some(name) = &self.name {
            state.serialize_field("name", name)?;
        }
        if !self.tool_calls.is_empty() {
            let encoded: Vec<Value> = self.tool_calls.iter().map(openai_tool_call_value).collect();
            state.serialize_field("tool_calls", &encoded)?;
        }
        state.end()
    }
}

impl<'de> Deserialize<'de> for ChatMessage {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        #[derive(Deserialize)]
        struct Raw {
            role: String,
            #[serde(default)]
            content: Option<String>,
            tool_call_id: Option<String>,
            name: Option<String>,
            #[serde(default)]
            tool_calls: Vec<Value>,
        }
        let raw = Raw::deserialize(deserializer)?;
        let mut tool_calls = Vec::new();
        for item in raw.tool_calls {
            tool_calls.push(parse_history_tool_call(&item).map_err(serde::de::Error::custom)?);
        }
        Ok(Self {
            role: raw.role,
            content: raw.content.unwrap_or_default(),
            tool_call_id: raw.tool_call_id,
            name: raw.name,
            tool_calls,
        })
    }
}

fn openai_tool_call_value(call: &ToolCallRequest) -> Value {
    serde_json::json!({
        "id": call.call_id,
        "type": "function",
        "function": {
            "name": call.tool_id,
            "arguments": call.arguments.to_string(),
        }
    })
}

fn parse_history_tool_call(raw: &Value) -> Result<ToolCallRequest, String> {
    let object = raw
        .as_object()
        .ok_or_else(|| "tool_call nesne olmalıdır".to_string())?;
    let call_id = object
        .get("id")
        .or_else(|| object.get("call_id"))
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let tool_id = object
        .get("function")
        .and_then(|item| item.get("name"))
        .and_then(Value::as_str)
        .or_else(|| object.get("tool_id").and_then(Value::as_str))
        .or_else(|| object.get("name").and_then(Value::as_str))
        .unwrap_or("")
        .to_string();
    let arguments = object
        .get("function")
        .and_then(|item| item.get("arguments"))
        .cloned()
        .or_else(|| object.get("arguments").cloned())
        .unwrap_or(Value::Object(Default::default()));
    let arguments = match arguments {
        Value::String(text) => serde_json::from_str(&text).unwrap_or(Value::String(text)),
        other => other,
    };
    if call_id.is_empty() || tool_id.is_empty() {
        return Err("tool_call kimliği eksik".into());
    }
    Ok(ToolCallRequest {
        call_id,
        tool_id,
        arguments,
    })
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ToolCallRequest {
    pub call_id: String,
    pub tool_id: String,
    pub arguments: Value,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum ToolChoice {
    Auto,
    None,
    Required,
}

impl ToolChoice {
    pub fn as_openai(&self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::None => "none",
            Self::Required => "required",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ChatRequest {
    pub messages: Vec<ChatMessage>,
    pub model: Option<String>,
    pub tools: Vec<Value>,
    pub tool_choice: Option<ToolChoice>,
    pub temperature: Option<f64>,
    pub max_tokens: Option<u32>,
    pub timeout_ms: u64,
    pub stream: bool,
    #[serde(default)]
    pub enable_thinking: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Usage {
    pub prompt_tokens: u32,
    pub completion_tokens: u32,
    pub total_tokens: u32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ChatResponse {
    pub content: Option<String>,
    pub reasoning_content: Option<String>,
    pub tool_calls: Vec<ToolCallRequest>,
    pub finish_reason: Option<String>,
    pub usage: Option<Usage>,
    pub model: Option<String>,
    pub request_id: Option<String>,
}

impl ChatResponse {
    pub fn visible_content(&self) -> Option<&str> {
        self.content
            .as_deref()
            .map(str::trim)
            .filter(|text| !text.is_empty())
    }

    pub fn has_reasoning(&self) -> bool {
        self.reasoning_content
            .as_deref()
            .map(str::trim)
            .is_some_and(|text| !text.is_empty())
    }

    pub fn is_reasoning_only(&self) -> bool {
        self.visible_content().is_none() && self.tool_calls.is_empty() && self.has_reasoning()
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum StreamEvent {
    ContentDelta {
        text: String,
    },
    ReasoningDelta {
        text: String,
    },
    ToolCallDelta {
        call_id: Option<String>,
        tool_id: Option<String>,
        arguments_delta: String,
    },
    FinishReason {
        reason: String,
    },
    Usage {
        usage: Usage,
    },
    Completed,
    Error {
        message: String,
    },
}
