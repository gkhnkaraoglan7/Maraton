use maraton_core::MaratonCore;
use maraton_model::{CancellationToken, ChatRequest, ModelError};
use maraton_verification::{UnimplementedVerifier, VerificationRequest, Verifier};

#[test]
fn core_opens_without_execution_or_model() {
    let root = std::env::temp_dir().join(format!(
        "maraton-core-{}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let core = MaratonCore::open(&root).unwrap();
    assert!(!core.execution_enabled());
    let err = core
        .model()
        .chat(
            &ChatRequest {
                messages: vec![],
                tools: vec![],
                timeout_ms: 10,
            },
            &CancellationToken::default(),
        )
        .unwrap_err();
    assert_eq!(err, ModelError::NotConnected);
    let verify = UnimplementedVerifier
        .verify(&VerificationRequest {
            task_id: "t1".into(),
            expected_result: "ok".into(),
            actual_result: "ok".into(),
            evidence_ids: vec![],
        })
        .unwrap_err();
    assert_eq!(
        verify,
        maraton_verification::VerificationError::NotImplemented
    );
}
