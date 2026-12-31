use crate::error::ModelError;
use crate::qwen_xml::apply_qwen_tool_calls;
use crate::tools::parse_openai_tool_call;
use crate::types::{ChatResponse, StreamEvent, ToolCallRequest, Usage};
use serde_json::Value;
use std::collections::BTreeMap;

#[derive(Default)]
struct PartialToolCall {
    call_id: Option<String>,
    tool_id: Option<String>,
    arguments: String,
}

pub struct StreamAssembler {
    content: String,
    tool_calls: BTreeMap<u64, PartialToolCall>,
    finish_reason: Option<String>,
    usage: Option<Usage>,
    request_id: Option<String>,
    model: Option<String>,
}

impl StreamAssembler {
    pub fn new() -> Self {
        Self {
            content: String::new(),
            tool_calls: BTreeMap::new(),
            finish_reason: None,
            usage: None,
            request_id: None,
            model: None,
        }
    }

    pub fn push_data(
        &mut self,
        data: &str,
        on_event: &mut (dyn FnMut(StreamEvent) + Send),
    ) -> Result<bool, ModelError> {
        if data.trim() == "[DONE]" {
            return Ok(true);
        }
        let payload: Value = serde_json::from_str(data)
            .map_err(|_| ModelError::InvalidJson("akış parçası JSON değil".into()))?;
        if let Some(id) = payload.get("id").and_then(Value::as_str) {
            self.request_id = Some(id.to_string());
        }
        if let Some(model) = payload.get("model").and_then(Value::as_str) {
            self.model = Some(model.to_string());
        }
        if let Some(usage) = payload.get("usage") {
            let parsed = parse_usage(usage)?;
            on_event(StreamEvent::Usage {
                usage: parsed.clone(),
            });
            self.usage = Some(parsed);
        }
        let Some(choices) = payload.get("choices").and_then(Value::as_array) else {
            if payload.get("usage").is_some() {
                return Ok(false);
            }
            return Err(ModelError::InvalidResponse("choices eksik".into()));
        };
        let Some(choice) = choices.first() else {
            return Err(ModelError::InvalidResponse("choices boş".into()));
        };
        if let Some(reason) = choice.get("finish_reason").and_then(Value::as_str) {
            self.finish_reason = Some(reason.to_string());
            on_event(StreamEvent::FinishReason {
                reason: reason.to_string(),
            });
        }
        if let Some(delta) = choice.get("delta") {
            if let Some(text) = delta.get("content").and_then(Value::as_str) {
                self.content.push_str(text);
                on_event(StreamEvent::ContentDelta {
                    text: text.to_string(),
                });
            }
            if let Some(calls) = delta.get("tool_calls").and_then(Value::as_array) {
                for call in calls {
                    let index = call.get("index").and_then(Value::as_u64).unwrap_or(0);
                    let entry = self.tool_calls.entry(index).or_default();
                    if let Some(id) = call.get("id").and_then(Value::as_str) {
                        entry.call_id = Some(id.to_string());
                    }
                    if let Some(function) = call.get("function") {
                        if let Some(name) = function.get("name").and_then(Value::as_str) {
                            entry.tool_id = Some(name.to_string());
                        }
                        if let Some(arguments) = function.get("arguments").and_then(Value::as_str) {
                            entry.arguments.push_str(arguments);
                            on_event(StreamEvent::ToolCallDelta {
                                call_id: entry.call_id.clone(),
                                tool_id: entry.tool_id.clone(),
                                arguments_delta: arguments.to_string(),
                            });
                        }
                    }
                }
            }
        }
        Ok(false)
    }

    pub fn finish(self) -> Result<ChatResponse, ModelError> {
        let mut tool_calls = Vec::new();
        for (_, partial) in self.tool_calls {
            let call_id = partial
                .call_id
                .ok_or_else(|| ModelError::InvalidToolCall("call_id eksik".into()))?;
            let tool_id = partial
                .tool_id
                .ok_or_else(|| ModelError::InvalidToolCall("tool_id eksik".into()))?;
            if partial.arguments.trim().is_empty() {
                return Err(ModelError::InvalidToolCall("arguments eksik".into()));
            }
            let parsed: Value = serde_json::from_str(&partial.arguments)
                .map_err(|_| ModelError::InvalidToolCall("eksik tool call JSON".into()))?;
            if !parsed.is_object() {
                return Err(ModelError::InvalidToolCall(
                    "arguments JSON object olmalıdır".into(),
                ));
            }
            tool_calls.push(ToolCallRequest {
                call_id,
                tool_id,
                arguments: parsed,
            });
        }
        if self.content.is_empty() && tool_calls.is_empty() {
            return Err(ModelError::InvalidResponse(
                "akış içerik veya tool call üretmedi".into(),
            ));
        }
        let content = if self.content.is_empty() {
            None
        } else {
            Some(self.content)
        };
        let (content, tool_calls) = apply_qwen_tool_calls(content, tool_calls)?;
        if content.as_ref().is_none_or(|text| text.is_empty()) && tool_calls.is_empty() {
            return Err(ModelError::InvalidResponse(
                "akış içerik veya tool call üretmedi".into(),
            ));
        }
        Ok(ChatResponse {
            content,
            tool_calls,
            finish_reason: self.finish_reason,
            usage: self.usage,
            model: self.model,
            request_id: self.request_id,
        })
    }
}

pub fn parse_usage(value: &Value) -> Result<Usage, ModelError> {
    let object = value
        .as_object()
        .ok_or_else(|| ModelError::InvalidResponse("usage nesne olmalıdır".into()))?;
    Ok(Usage {
        prompt_tokens: required_u32(object, "prompt_tokens")?,
        completion_tokens: required_u32(object, "completion_tokens")?,
        total_tokens: required_u32(object, "total_tokens")?,
    })
}

pub fn parse_chat_response(payload: &Value) -> Result<ChatResponse, ModelError> {
    let object = payload
        .as_object()
        .ok_or_else(|| ModelError::InvalidResponse("yanıt nesne olmalıdır".into()))?;
    let choices = object
        .get("choices")
        .and_then(Value::as_array)
        .ok_or_else(|| ModelError::InvalidResponse("choices eksik".into()))?;
    let choice = choices
        .first()
        .ok_or_else(|| ModelError::InvalidResponse("choices boş".into()))?;
    let message = choice
        .get("message")
        .and_then(Value::as_object)
        .ok_or_else(|| ModelError::InvalidResponse("message eksik".into()))?;
    let content = match message.get("content") {
        None | Some(Value::Null) => None,
        Some(Value::String(text)) => Some(text.clone()),
        Some(_) => {
            return Err(ModelError::InvalidResponse(
                "message.content string olmalıdır".into(),
            ))
        }
    };
    let mut tool_calls = Vec::new();
    if let Some(raw_calls) = message.get("tool_calls") {
        let calls = raw_calls
            .as_array()
            .ok_or_else(|| ModelError::InvalidToolCall("tool_calls liste olmalıdır".into()))?;
        for call in calls {
            tool_calls.push(parse_openai_tool_call(call)?);
        }
    }
    let (content, tool_calls) = apply_qwen_tool_calls(content, tool_calls)?;
    if content.as_ref().is_none_or(|text| text.is_empty()) && tool_calls.is_empty() {
        return Err(ModelError::InvalidResponse(
            "content veya tool_calls gerekli".into(),
        ));
    }
    let finish_reason = match choice.get("finish_reason") {
        None | Some(Value::Null) => None,
        Some(Value::String(text)) => Some(text.clone()),
        Some(_) => {
            return Err(ModelError::InvalidResponse(
                "finish_reason string olmalıdır".into(),
            ))
        }
    };
    let usage = match object.get("usage") {
        None | Some(Value::Null) => None,
        Some(value) => Some(parse_usage(value)?),
    };
    Ok(ChatResponse {
        content,
        tool_calls,
        finish_reason,
        usage,
        model: object
            .get("model")
            .and_then(Value::as_str)
            .map(ToString::to_string),
        request_id: object
            .get("id")
            .and_then(Value::as_str)
            .map(ToString::to_string),
    })
}

fn required_u32(
    object: &serde_json::Map<String, Value>,
    key: &str,
) -> Result<u32, ModelError> {
    object
        .get(key)
        .and_then(Value::as_u64)
        .map(|value| value as u32)
        .ok_or_else(|| ModelError::InvalidResponse(format!("usage.{key} eksik")))
}

pub fn split_sse_events(buffer: &mut String) -> Vec<String> {
    let mut events = Vec::new();
    while let Some(index) = buffer.find("\n\n") {
        let raw = buffer[..index].to_string();
        buffer.drain(..index + 2);
        let mut data_lines = Vec::new();
        for line in raw.lines() {
            if let Some(rest) = line.strip_prefix("data:") {
                data_lines.push(rest.trim_start().to_string());
            }
        }
        if !data_lines.is_empty() {
            events.push(data_lines.join("\n"));
        }
    }
    events
}
