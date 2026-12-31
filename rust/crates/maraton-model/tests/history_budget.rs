use maraton_model::{
    estimate_tool_catalog_tokens, measure_request_budget, ConversationContext,
    DefaultHistoryCompactor, ModelError, TOKEN_ESTIMATE_KIND,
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
