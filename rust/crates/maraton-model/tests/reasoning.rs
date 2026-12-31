use maraton_model::{parse_chat_response, ChatMessage, StreamAssembler, StreamEvent};
use serde_json::json;

fn payload(message: serde_json::Value) -> serde_json::Value {
    json!({
        "id": "req-reason",
        "model": "Qwen3.5-9B",
        "choices": [{
            "message": message,
            "finish_reason": "stop"
        }]
    })
}

#[test]
fn content_filled_reasoning_empty() {
    let response = parse_chat_response(&payload(json!({
        "role": "assistant",
        "content": "4",
        "reasoning_content": ""
    })))
    .unwrap();
    assert_eq!(response.visible_content(), Some("4"));
    assert!(!response.has_reasoning());
    assert!(response.tool_calls.is_empty());
}

#[test]
fn content_empty_reasoning_filled() {
    let response = parse_chat_response(&payload(json!({
        "role": "assistant",
        "content": "",
        "reasoning_content": "önce dosyayı okumalıyım"
    })))
    .unwrap();
    assert!(response.visible_content().is_none());
    assert!(response.has_reasoning());
    assert!(response.is_reasoning_only());
    assert!(response.tool_calls.is_empty());
}

#[test]
fn content_empty_tool_calls_filled() {
    let response = parse_chat_response(&payload(json!({
        "role": "assistant",
        "content": null,
        "reasoning_content": "",
        "tool_calls": [{
            "id": "call-1",
            "type": "function",
            "function": {"name": "fs.list_directory", "arguments": "{\"path\":\".\"}"}
        }]
    })))
    .unwrap();
    assert!(response.visible_content().is_none());
    assert_eq!(response.tool_calls.len(), 1);
    assert_eq!(response.tool_calls[0].call_id, "call-1");
}

#[test]
fn content_filled_tool_calls_filled() {
    let response = parse_chat_response(&payload(json!({
        "role": "assistant",
        "content": "listeliyorum",
        "tool_calls": [{
            "id": "call-2",
            "type": "function",
            "function": {"name": "fs.read_file", "arguments": "{\"path\":\"README.md\"}"}
        }]
    })))
    .unwrap();
    assert_eq!(response.visible_content(), Some("listeliyorum"));
    assert_eq!(response.tool_calls[0].tool_id, "fs.read_file");
}

#[test]
fn content_and_reasoning_and_tool_calls_empty_is_invalid() {
    let err = parse_chat_response(&payload(json!({
        "role": "assistant",
        "content": "",
        "reasoning_content": ""
    })))
    .unwrap_err();
    assert!(
        err.to_string().contains("gerekli")
            || err.to_string().contains("eksik")
            || err.to_string().contains("üretmedi")
            || err.to_string().contains("tool_calls")
    );
}

#[test]
fn reasoning_does_not_replace_tool_calls() {
    let response = parse_chat_response(&payload(json!({
        "role": "assistant",
        "content": "",
        "reasoning_content": "<tool_call>\n<function=fs.read_file>\n<parameter=path>\nsecret\n</parameter>\n</function>\n</tool_call>",
        "tool_calls": [{
            "id": "call-keep",
            "type": "function",
            "function": {"name": "fs.list_directory", "arguments": "{\"path\":\".\"}"}
        }]
    })))
    .unwrap();
    assert_eq!(response.tool_calls.len(), 1);
    assert_eq!(response.tool_calls[0].call_id, "call-keep");
    assert_eq!(response.tool_calls[0].tool_id, "fs.list_directory");
}

#[test]
fn streaming_reasoning_delta_is_kept_separate() {
    let mut assembler = StreamAssembler::new();
    let mut events = Vec::new();
    assembler
        .push_data(
            r#"{"id":"s1","choices":[{"delta":{"reasoning_content":"iç "},"finish_reason":null}]}"#,
            &mut |event| events.push(event),
        )
        .unwrap();
    assembler
        .push_data(
            r#"{"choices":[{"delta":{"reasoning_content":"düşünce"},"finish_reason":"stop"}]}"#,
            &mut |event| events.push(event),
        )
        .unwrap();
    let response = assembler.finish().unwrap();
    assert!(response.is_reasoning_only());
    assert!(response.visible_content().is_none());
    assert!(events
        .iter()
        .any(|event| matches!(event, StreamEvent::ReasoningDelta { .. })));
    assert!(!events
        .iter()
        .any(|event| matches!(event, StreamEvent::ContentDelta { .. })));
}

#[test]
fn streaming_tool_call_and_reasoning_together() {
    let mut assembler = StreamAssembler::new();
    assembler
        .push_data(
            r#"{"choices":[{"delta":{"reasoning_content":"araç seçeceğim","tool_calls":[{"index":0,"id":"call-9","function":{"name":"fs.file_metadata","arguments":"{\"path\":\"README.md\"}"}}]},"finish_reason":"tool_calls"}]}"#,
            &mut |_| {},
        )
        .unwrap();
    let response = assembler.finish().unwrap();
    assert!(response.has_reasoning());
    assert_eq!(response.tool_calls.len(), 1);
    assert_eq!(response.tool_calls[0].call_id, "call-9");
    assert_eq!(response.tool_calls[0].tool_id, "fs.file_metadata");
}

#[test]
fn assistant_tool_call_history_serializes_openai_shape() {
    let message = ChatMessage::assistant_tool_calls(
        "",
        vec![maraton_model::ToolCallRequest {
            call_id: "call-1".into(),
            tool_id: "fs.list_directory".into(),
            arguments: json!({"path": "."}),
        }],
    );
    let encoded = serde_json::to_value(&message).unwrap();
    assert_eq!(encoded["role"], "assistant");
    assert_eq!(encoded["tool_calls"][0]["id"], "call-1");
    assert_eq!(encoded["tool_calls"][0]["type"], "function");
    assert_eq!(
        encoded["tool_calls"][0]["function"]["name"],
        "fs.list_directory"
    );
    let args: serde_json::Value = serde_json::from_str(
        encoded["tool_calls"][0]["function"]["arguments"]
            .as_str()
            .unwrap(),
    )
    .unwrap();
    assert_eq!(args["path"], ".");
}
