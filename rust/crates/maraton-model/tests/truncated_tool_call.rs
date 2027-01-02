use maraton_model::parse_chat_response;
use serde_json::json;

#[test]
fn truncated_unclosed_tool_xml_is_not_a_successful_tool_call() {
    let payload = json!({
        "id": "req-trunc",
        "model": "Qwen3.5-9B",
        "choices": [{
            "finish_reason": "length",
            "message": {
                "role": "assistant",
                "content": "<tool_call>\n<function=fs.write_file>\n<parameter=path>\nlive10.txt\n</parameter>",
                "reasoning_content": "dosyayı yazacağım"
            }
        }],
        "usage": {"prompt_tokens": 10, "completion_tokens": 512, "total_tokens": 522}
    });
    let response = parse_chat_response(&payload)
        .expect("kesik tool XML yanıtı TruncatedOutput için ayrıştırılmalı");
    assert!(
        response.tool_calls.is_empty(),
        "yarım tool call çalıştırılmamalı: {:?}",
        response.tool_calls
    );
    assert_eq!(response.finish_reason.as_deref(), Some("length"));
}

#[test]
fn truncated_openai_tool_arguments_are_not_executed() {
    let payload = json!({
        "id": "req-trunc-json",
        "model": "Qwen3.5-9B",
        "choices": [{
            "finish_reason": "length",
            "message": {
                "role": "assistant",
                "content": null,
                "tool_calls": [{
                    "id": "call-1",
                    "type": "function",
                    "function": {
                        "name": "fs.write_file",
                        "arguments": "{\"path\":\"live10.txt\",\"content\":\"MARATON"
                    }
                }]
            }
        }],
        "usage": {"prompt_tokens": 10, "completion_tokens": 512, "total_tokens": 522}
    });
    let response =
        parse_chat_response(&payload).expect("kesik arguments yanıtı reddedilmeden sınıflanmalı");
    assert!(
        response.tool_calls.is_empty(),
        "yarım JSON arguments tool call sayılmamalı: {:?}",
        response.tool_calls
    );
    assert_eq!(response.finish_reason.as_deref(), Some("length"));
}
