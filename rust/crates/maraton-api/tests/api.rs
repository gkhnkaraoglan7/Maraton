use maraton_api::{ApiError, ApiSurface};
use maraton_core::MaratonCore;

#[test]
fn api_does_not_start_server() {
    let root = std::env::temp_dir().join("maraton-api-surface");
    let core = MaratonCore::open_with_roots(&root, &root.join("memory")).unwrap();
    let api = ApiSurface::localhost_default();
    assert_eq!(api.bind_host, "127.0.0.1");
    assert_eq!(api.start(&core).unwrap_err(), ApiError::ServerDisabled);
}
