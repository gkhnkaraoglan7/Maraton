use crate::error::ModelError;
use crate::types::ToolCallRequest;
use serde_json::{Map, Value};

const TOOL_OPEN: &str = "<tool_call>";
const TOOL_CLOSE: &str = "</tool_call>";
const FUNCTION_OPEN: &str = "<function=";
const FUNCTION_CLOSE: &str = "</function>";
const PARAM_OPEN: &str = "<parameter=";
const PARAM_CLOSE: &str = "</parameter>";

pub fn parse_qwen_xml_tool_calls(text: &str) -> Result<Vec<ToolCallRequest>, ModelError> {
    if !looks_like_qwen_tool_markup(text) {
        return Ok(Vec::new());
    }
    if text.contains("<tool_call") && !text.contains(TOOL_OPEN) {
        return Err(ModelError::InvalidToolCall(
            "Qwen tool_call etiketi bozuk".into(),
        ));
    }
    let mut calls = Vec::new();
    let mut rest = text;
    let mut index = 0usize;
    while let Some(start) = rest.find(TOOL_OPEN) {
        let after_open = &rest[start + TOOL_OPEN.len()..];
        let Some(end) = after_open.find(TOOL_CLOSE) else {
            return Err(ModelError::InvalidToolCall(
                "kapanmamış tool_call etiketi".into(),
            ));
        };
        let inner = &after_open[..end];
        if inner.contains(TOOL_OPEN) || inner.contains("<tool_call") {
            return Err(ModelError::InvalidToolCall(
                "iç içe tool_call reddedildi".into(),
            ));
        }
        calls.push(parse_tool_call_inner(inner, index)?);
        index += 1;
        rest = &after_open[end + TOOL_CLOSE.len()..];
    }
    if calls.is_empty() {
        return Err(ModelError::InvalidToolCall(
            "Qwen araç çağrısı tamamlanmadı".into(),
        ));
    }
    if rest.contains("<tool_call") || rest.contains(FUNCTION_OPEN) {
        return Err(ModelError::InvalidToolCall(
            "artık Qwen araç işaretlemesi geçersiz".into(),
        ));
    }
    Ok(calls)
}

pub fn apply_qwen_tool_calls(
    content: Option<String>,
    tool_calls: Vec<ToolCallRequest>,
) -> Result<(Option<String>, Vec<ToolCallRequest>), ModelError> {
    if !tool_calls.is_empty() {
        return Ok((content, tool_calls));
    }
    let Some(text) = content else {
        return Ok((None, tool_calls));
    };
    if !looks_like_qwen_tool_markup(&text) {
        return Ok((Some(text), tool_calls));
    }
    let parsed = parse_qwen_xml_tool_calls(&text)?;
    let stripped = strip_tool_markup(&text);
    Ok((
        if stripped.trim().is_empty() {
            None
        } else {
            Some(stripped)
        },
        parsed,
    ))
}

pub fn looks_like_qwen_tool_markup(text: &str) -> bool {
    text.contains("<tool_call") || text.contains(FUNCTION_OPEN)
}

fn parse_tool_call_inner(inner: &str, index: usize) -> Result<ToolCallRequest, ModelError> {
    let function_start = inner
        .find(FUNCTION_OPEN)
        .ok_or_else(|| ModelError::InvalidToolCall("Qwen function etiketi eksik".into()))?;
    let after_function = &inner[function_start + FUNCTION_OPEN.len()..];
    let name_end = after_function
        .find('>')
        .ok_or_else(|| ModelError::InvalidToolCall("Qwen function etiketi kapanmadı".into()))?;
    let tool_id = after_function[..name_end].trim();
    if tool_id.is_empty() || tool_id.contains('<') || tool_id.contains(' ') {
        return Err(ModelError::InvalidToolCall(
            "Qwen function adı geçersiz".into(),
        ));
    }
    let body = &after_function[name_end + 1..];
    let body = body.strip_suffix(FUNCTION_CLOSE).unwrap_or(body);
    if body.contains(FUNCTION_OPEN) {
        return Err(ModelError::InvalidToolCall(
            "iç içe function reddedildi".into(),
        ));
    }
    let arguments = parse_parameters(body)?;
    Ok(ToolCallRequest {
        call_id: format!("qwen-xml-{}", index + 1),
        tool_id: tool_id.to_string(),
        arguments: Value::Object(arguments),
    })
}

fn parse_parameters(body: &str) -> Result<Map<String, Value>, ModelError> {
    let mut arguments = Map::new();
    let mut rest = body;
    while let Some(start) = rest.find(PARAM_OPEN) {
        let after_open = &rest[start + PARAM_OPEN.len()..];
        let name_end = after_open.find('>').ok_or_else(|| {
            ModelError::InvalidToolCall("Qwen parameter etiketi kapanmadı".into())
        })?;
        let name = after_open[..name_end].trim();
        if name.is_empty() || name.contains('<') {
            return Err(ModelError::InvalidToolCall(
                "Qwen parameter adı geçersiz".into(),
            ));
        }
        if arguments.contains_key(name) {
            return Err(ModelError::InvalidToolCall(format!(
                "yinelenen parameter: {name}"
            )));
        }
        let value_region = &after_open[name_end + 1..];
        let (value, consumed) = take_parameter_value(value_region)?;
        if contains_control_markup(&value) {
            return Err(ModelError::InvalidToolCall(
                "parameter içinde sahte veya iç içe araç çağrısı".into(),
            ));
        }
        arguments.insert(name.to_string(), Value::String(value));
        rest = &value_region[consumed..];
    }
    if rest.contains("<parameter") {
        return Err(ModelError::InvalidToolCall(
            "bozuk parameter etiketi".into(),
        ));
    }
    Ok(arguments)
}

fn take_parameter_value(region: &str) -> Result<(String, usize), ModelError> {
    let close_param = region.find(PARAM_CLOSE);
    let next_param = region.find(PARAM_OPEN);
    let close_function = region.find(FUNCTION_CLOSE);
    let end = [close_param, next_param, close_function]
        .into_iter()
        .flatten()
        .min()
        .unwrap_or(region.len());
    if region[end..].starts_with("<parameter") && !region[end..].starts_with(PARAM_OPEN) {
        return Err(ModelError::InvalidToolCall(
            "bozuk parameter etiketi".into(),
        ));
    }
    let mut value = region[..end].to_string();
    if let Some(stripped) = value.strip_prefix('\n') {
        value = stripped.to_string();
    }
    let closed_by_param = region[end..].starts_with(PARAM_CLOSE);
    if closed_by_param {
        // XML biçimindeki kapanış öncesi tek satır sonu işaretlemedir.
        // İçerikteki asıl satır sonu bundan önce durur ve korunur.
        if let Some(stripped) = value.strip_suffix('\n') {
            value = stripped.to_string();
        }
    } else {
        value = value.trim_end().to_string();
    }
    let consumed = if closed_by_param {
        end + PARAM_CLOSE.len()
    } else {
        end
    };
    Ok((value, consumed))
}

fn contains_control_markup(value: &str) -> bool {
    value.contains("<tool_call")
        || value.contains(TOOL_CLOSE)
        || value.contains(FUNCTION_OPEN)
        || value.contains(FUNCTION_CLOSE)
        || value.contains(PARAM_OPEN)
        || value.contains(PARAM_CLOSE)
}

fn strip_tool_markup(text: &str) -> String {
    let mut output = String::new();
    let mut rest = text;
    while let Some(start) = rest.find(TOOL_OPEN) {
        output.push_str(&rest[..start]);
        let after_open = &rest[start + TOOL_OPEN.len()..];
        if let Some(end) = after_open.find(TOOL_CLOSE) {
            rest = &after_open[end + TOOL_CLOSE.len()..];
        } else {
            break;
        }
    }
    output.push_str(rest);
    output
}
