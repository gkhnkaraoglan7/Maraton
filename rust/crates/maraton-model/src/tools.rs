use crate::error::ModelError;
use crate::types::ToolCallRequest;
use serde_json::Value;
use std::collections::HashSet;

#[derive(Debug, Clone, PartialEq)]
pub struct ValidatedToolCall {
    pub call_id: String,
    pub tool_id: String,
    pub arguments: Value,
}

pub fn validate_tool_call(
    raw: &Value,
    catalog: &HashSet<String>,
    seen_ids: &mut HashSet<String>,
) -> Result<ValidatedToolCall, ModelError> {
    let object = raw
        .as_object()
        .ok_or_else(|| ModelError::InvalidToolCall("tool call nesne olmalıdır".into()))?;
    let call_id = object
        .get("call_id")
        .or_else(|| object.get("id"))
        .and_then(Value::as_str)
        .filter(|value| !value.is_empty())
        .ok_or_else(|| ModelError::InvalidToolCall("call_id eksik".into()))?;
    let tool_id = object
        .get("tool_id")
        .or_else(|| object.get("name"))
        .and_then(Value::as_str)
        .or_else(|| {
            object
                .get("function")
                .and_then(|item| item.get("name"))
                .and_then(Value::as_str)
        })
        .filter(|value| !value.is_empty())
        .ok_or_else(|| ModelError::InvalidToolCall("tool_id eksik".into()))?;
    let arguments_value = object
        .get("arguments")
        .or_else(|| {
            object
                .get("function")
                .and_then(|item| item.get("arguments"))
        })
        .ok_or_else(|| ModelError::InvalidToolCall("arguments eksik".into()))?;
    let arguments = parse_arguments(arguments_value)?;
    if !catalog.contains(tool_id) {
        return Err(ModelError::InvalidToolCall(format!(
            "bilinmeyen tool_id: {tool_id}"
        )));
    }
    if !seen_ids.insert(call_id.to_string()) {
        return Err(ModelError::InvalidToolCall(
            "aynı call_id tekrar işlenemez".into(),
        ));
    }
    let _ignored_risk = object.get("risk_level");
    let _ignored_permissions = object.get("permissions");
    Ok(ValidatedToolCall {
        call_id: call_id.to_string(),
        tool_id: tool_id.to_string(),
        arguments,
    })
}

pub fn parse_openai_tool_call(raw: &Value) -> Result<ToolCallRequest, ModelError> {
    let object = raw
        .as_object()
        .ok_or_else(|| ModelError::InvalidToolCall("tool call nesne olmalıdır".into()))?;
    let call_id = object
        .get("id")
        .and_then(Value::as_str)
        .filter(|value| !value.is_empty())
        .ok_or_else(|| ModelError::InvalidToolCall("call_id eksik".into()))?;
    let function = object
        .get("function")
        .and_then(Value::as_object)
        .ok_or_else(|| ModelError::InvalidToolCall("function eksik".into()))?;
    let tool_id = function
        .get("name")
        .and_then(Value::as_str)
        .filter(|value| !value.is_empty())
        .ok_or_else(|| ModelError::InvalidToolCall("tool_id eksik".into()))?;
    let raw_arguments = function
        .get("arguments")
        .ok_or_else(|| ModelError::InvalidToolCall("arguments eksik".into()))?;
    let arguments = match parse_arguments(raw_arguments) {
        Ok(value) => value,
        Err(_) => raw_arguments.clone(),
    };
    Ok(ToolCallRequest {
        call_id: call_id.to_string(),
        tool_id: tool_id.to_string(),
        arguments,
    })
}

pub fn reject_unknown_parameters(arguments: &Value, schema: &Value) -> Result<(), ModelError> {
    let object = arguments
        .as_object()
        .ok_or_else(|| ModelError::InvalidToolCall("arguments JSON object olmalıdır".into()))?;
    let Some(properties) = schema.get("properties").and_then(Value::as_object) else {
        return Ok(());
    };
    for key in object.keys() {
        if !properties.contains_key(key) {
            return Err(ModelError::InvalidToolCall(format!(
                "bilinmeyen parameter: {key}"
            )));
        }
    }
    Ok(())
}

fn parse_arguments(value: &Value) -> Result<Value, ModelError> {
    match value {
        Value::Object(_) => Ok(value.clone()),
        Value::String(text) => {
            let parsed: Value = serde_json::from_str(text)
                .map_err(|_| ModelError::InvalidToolCall("arguments JSON bozuk".into()))?;
            if parsed.is_object() {
                Ok(parsed)
            } else {
                Err(ModelError::InvalidToolCall(
                    "arguments JSON object olmalıdır".into(),
                ))
            }
        }
        _ => Err(ModelError::InvalidToolCall(
            "arguments JSON object olmalıdır".into(),
        )),
    }
}
