use maraton_model::{
    compact_history_keep, estimate_tool_catalog_tokens, measure_request_budget,
    ConversationContext, DefaultHistoryCompactor, ModelError, TOKEN_ESTIMATE_KIND,
};
use serde_json::json;

#[test]
fn token_estimate_is_marked_approximate() {
    assert_eq!(TOKEN_ESTIMATE_KIND, "approximate");
}

#[test]
fn catalog_cost_is_counted_before_request() {
    let tools = vec![json!({
        "type": "function",
        "function": {
            "name": "fs.read_file",
            "description": "Proje dosyasını sınırlı okur",
            "parameters": {"type":"object","properties":{"path":{"type":"string"}}}
        }
    })];
    let catalog = estimate_tool_catalog_tokens(&tools);
    assert!(catalog > 0);
    let mut context = ConversationContext::new(64);
    context.set_system("sistem");
    context.push_user("dosyayı oku");
    let budget = measure_request_budget(context.messages(), &tools, 16, 64);
    assert_eq!(budget.tool_tokens, catalog);
    assert!(budget.total > budget.message_tokens);
    assert!(matches!(
        context.ensure_request_budget(&tools, 16, None),
        Err(ModelError::ContextOverflow)
    ));
}

#[test]
fn default_compactor_keeps_first_user_goal() {
    let mut context = ConversationContext::new(400);
    context.set_system("sistem");
    context.push_user("ilk hedef");
    for index in 0..12 {
        context.push_assistant(format!("eski yanıt {index} uzun uzun uzun"));
    }
    let compacted = context
        .ensure_request_budget(&[], 0, Some(&DefaultHistoryCompactor))
        .unwrap();
    assert!(compacted
        .messages()
        .iter()
        .any(|item| item.role == "user" && item.content == "ilk hedef"));
}

#[test]
fn compact_keep_two_preserves_latest_tool_pair_and_goal() {
    let mut context = ConversationContext::new(10240);
    context.set_system("sistem");
    context.push_user("ilk hedef");
    context.push_assistant_tool_calls(
        "",
        vec![maraton_model::ToolCallRequest {
            call_id: "old".into(),
            tool_id: "fs.read_file".into(),
            arguments: json!({"path": "docs/SECURITY.md"}),
        }],
    );
    context.push_tool(
        "old",
        "fs.read_file",
        "{\"tool_id\":\"fs.read_file\",\"output\":{\"content\":\"eski güvenlik\"}}",
    );
    context.push_assistant_tool_calls(
        "",
        vec![maraton_model::ToolCallRequest {
            call_id: "new".into(),
            tool_id: "memory.create".into(),
            arguments: json!({"title": "çelişki"}),
        }],
    );
    context.push_tool(
        "new",
        "memory.create",
        "{\"tool_id\":\"memory.create\",\"output\":{\"content\":\"Gereksinim B geçerlidir\"}}",
    );
    let compacted = compact_history_keep(&context, 2).unwrap();
    let roles: Vec<_> = compacted
        .messages()
        .iter()
        .map(|item| item.role.as_str())
        .collect();
    assert!(
        compacted
            .messages()
            .iter()
            .any(|item| item.role == "user" && item.content == "ilk hedef"),
        "sıkı sıkıştırma ilk hedefi korumalı: {roles:?}"
    );
    assert!(
        compacted
            .messages()
            .iter()
            .any(|item| item.role == "tool" && item.content.contains("Gereksinim B")),
        "sıkı sıkıştırma son araç sonucunu korumalı: {roles:?}"
    );
    assert!(
        !compacted
            .messages()
            .iter()
            .any(|item| item.content.contains("eski güvenlik")),
        "sıkı sıkıştırma eski dosya okumasını düşürmeli: {roles:?}"
    );
}
