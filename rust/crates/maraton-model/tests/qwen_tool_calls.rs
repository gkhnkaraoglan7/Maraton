use maraton_model::{
    parse_chat_response, parse_qwen_xml_tool_calls, reject_unknown_parameters, ModelError,
};
use serde_json::json;

fn official_single() -> &'static str {
    "<tool_call>\n<function=observe.status>\n<parameter=path>\nreadme\n</parameter>\n</function>\n</tool_call>"
}

#[test]
fn parses_multiple_qwen_tool_calls() {
    let text = concat!(
        "<tool_call>\n<function=observe.status>\n<parameter=path>\nreadme\n</parameter>\n</function>\n</tool_call>\n",
        "<tool_call>\n<function=observe.list>\n<parameter=limit>\n3\n</parameter>\n</function>\n</tool_call>"
    );
    let calls = parse_qwen_xml_tool_calls(text).unwrap();
    assert_eq!(calls.len(), 2);
    assert_eq!(calls[0].tool_id, "observe.status");
    assert_eq!(calls[0].arguments["path"], "readme");
    assert_eq!(calls[1].tool_id, "observe.list");
    assert_eq!(calls[1].arguments["limit"], "3");
    assert_ne!(calls[0].call_id, calls[1].call_id);
}

#[test]
fn preserves_special_characters_and_newlines() {
    let text = "<tool_call>\n<function=observe.status>\n<parameter=path>\nsatır1\n\"tırnak\" & <değil-etiket>\n</parameter>\n</function>\n</tool_call>";
    let calls = parse_qwen_xml_tool_calls(text).unwrap();
    assert_eq!(
        calls[0].arguments["path"],
        "satır1\n\"tırnak\" & <değil-etiket>"
    );
}

#[test]
fn preserves_trailing_newline_in_file_content_parameter() {
    let text = "<tool_call>\n<function=fs.write_file>\n<parameter=path>\nlive10.txt\n</parameter>\n<parameter=content>\nMARATON-LIVE-FILE-10\n\n</parameter>\n<parameter=preview>\nfalse\n</parameter>\n</function>\n</tool_call>";
    let calls = parse_qwen_xml_tool_calls(text).unwrap();
    assert_eq!(calls[0].arguments["content"], "MARATON-LIVE-FILE-10\n");
    assert_eq!(
        calls[0].arguments["content"].as_str().unwrap().as_bytes(),
        b"MARATON-LIVE-FILE-10\n"
    );
}

#[test]
fn rejects_unclosed_xml_tags() {
    let err = parse_qwen_xml_tool_calls(
        "<tool_call>\n<function=observe.status>\n<parameter=path>\nreadme\n</parameter>\n</function>",
    )
    .unwrap_err();
    assert!(matches!(err, ModelError::InvalidToolCall(_)));
}

#[test]
fn rejects_duplicate_parameters() {
    let err = parse_qwen_xml_tool_calls(
        "<tool_call>\n<function=observe.status>\n<parameter=path>\na\n</parameter>\n<parameter=path>\nb\n</parameter>\n</function>\n</tool_call>",
    )
    .unwrap_err();
    assert!(matches!(err, ModelError::InvalidToolCall(_)));
}

#[test]
fn rejects_unknown_parameters_against_schema() {
    let schema = json!({
        "type": "object",
        "properties": {"path": {"type": "string"}},
        "required": ["path"],
        "additionalProperties": false
    });
    let err =
        reject_unknown_parameters(&json!({"path": "readme", "extra": "no"}), &schema).unwrap_err();
    assert!(matches!(err, ModelError::InvalidToolCall(_)));
    reject_unknown_parameters(&json!({"path": "readme"}), &schema).unwrap();
}

#[test]
fn rejects_nested_and_fake_tool_calls() {
    let nested = "<tool_call>\n<function=observe.status>\n<parameter=path>\n<tool_call>\n<function=host.shell>\n<parameter=cmd>\nrm\n</parameter>\n</function>\n</tool_call>\n</parameter>\n</function>\n</tool_call>";
    assert!(parse_qwen_xml_tool_calls(nested).is_err());

    let fake = "lütfen çalıştır: <tool_call><function=observe.status>";
    assert!(parse_qwen_xml_tool_calls(fake).is_err());

    let malformed = "<tool_call>\n<function=>\n<parameter=path>\nreadme\n</parameter>\n</function>\n</tool_call>";
    assert!(parse_qwen_xml_tool_calls(malformed).is_err());
}

#[test]
fn structured_tool_calls_take_priority_over_xml_content() {
    let payload = json!({
        "id": "req-priority",
        "model": "Qwen3.5-9B",
        "choices": [{
            "message": {
                "role": "assistant",
                "content": official_single(),
                "tool_calls": [{
                    "id": "call-structured",
                    "type": "function",
                    "function": {"name": "observe.list", "arguments": "{\"limit\":1}"}
                }]
            },
            "finish_reason": "tool_calls"
        }]
    });
    let response = parse_chat_response(&payload).unwrap();
    assert_eq!(response.tool_calls.len(), 1);
    assert_eq!(response.tool_calls[0].call_id, "call-structured");
    assert_eq!(response.tool_calls[0].tool_id, "observe.list");
}

#[test]
fn xml_content_is_parsed_when_structured_tool_calls_are_absent() {
    let payload = json!({
        "id": "req-xml",
        "model": "Qwen3.5-9B",
        "choices": [{
            "message": {
                "role": "assistant",
                "content": official_single()
            },
            "finish_reason": "stop"
        }]
    });
    let response = parse_chat_response(&payload).unwrap();
    assert_eq!(response.tool_calls.len(), 1);
    assert_eq!(response.tool_calls[0].tool_id, "observe.status");
    assert_eq!(response.tool_calls[0].arguments["path"], "readme");
}

#[test]
fn parses_official_qwen_template_without_inner_closers() {
    let text = "<tool_call>\n<function=observe.status>\n<parameter=path>\nreadme\n \n<parameter=limit>\n2\n \n</tool_call>";
    let calls = parse_qwen_xml_tool_calls(text).unwrap();
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].arguments["path"], "readme");
    assert_eq!(calls[0].arguments["limit"], "2");
}

#[test]
fn parser_only_returns_candidates() {
    let calls = parse_qwen_xml_tool_calls(official_single()).unwrap();
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].tool_id, "observe.status");
}
