#![cfg(feature = "test-support")]

use maraton_core::MaratonCore;
use maraton_model::DisconnectedModelClient;

#[test]
fn test_support_allows_mock_model_injection() {
    let root = std::env::temp_dir().join("maraton-core-test-support");
    let core =
        MaratonCore::open_with_model(&root, Box::new(DisconnectedModelClient), 4096).unwrap();
    assert_eq!(core.model().provider_status().kind, "disconnected");
    assert!(core.execution_enabled());
}

#[test]
fn test_support_cannot_change_production_core_model() {
    let root = std::env::temp_dir().join("maraton-core-test-support-lock");
    let mut production =
        MaratonCore::open_configured_with_roots(&root, &root.join("memory")).unwrap();
    assert!(production
        .set_model(Box::new(DisconnectedModelClient))
        .is_err());
    assert_eq!(production.model().provider_status().model, "Qwen3.5-9B");
}
