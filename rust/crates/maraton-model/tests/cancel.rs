use maraton_model::CancellationToken;
use std::time::Duration;

#[tokio::test]
async fn cancellation_token_starts_clear_and_cancels() {
    let token = CancellationToken::new();
    assert!(!token.is_cancelled());
    let waiter = token.clone();
    let handle = tokio::spawn(async move {
        waiter.cancelled().await;
        waiter.is_cancelled()
    });
    tokio::time::sleep(Duration::from_millis(20)).await;
    token.cancel();
    assert!(token.is_cancelled());
    assert!(handle.await.unwrap());
}

#[tokio::test]
async fn cloned_token_observes_same_cancellation() {
    let token = CancellationToken::default();
    let clone = token.clone();
    clone.cancel();
    assert!(token.is_cancelled());
    token.cancelled().await;
}
