use maraton_verification::{
    gui_session_available, VerificationEngine, VerificationRequest, VerificationRule,
    VerificationStatus,
};
use std::fs;
use std::path::PathBuf;

fn temp_root(name: &str) -> PathBuf {
    let root = std::env::temp_dir().join(format!(
        "maraton-gui-live-{name}-{}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    fs::create_dir_all(root.join("workspace")).unwrap();
    root
}

#[test]
fn live_gui_observation_binds_window_and_screenshot_or_fails_closed() {
    if !gui_session_available() {
        eprintln!("SKIPPED: GUI oturumu yok; canlı GUI collector testi çalıştırılmadı");
        return;
    }

    let root = temp_root("observe");
    let mut engine = VerificationEngine::open(&root).unwrap();
    let evidence = engine.collect_gui("task-live").unwrap_or_else(|error| {
        panic!("GUI oturumu var; canlı collector hatası test başarısızlığıdır: {error}");
    });

    let focused = evidence
        .metadata
        .get("focused_window")
        .and_then(|value| value.as_str())
        .unwrap_or("")
        .to_string();
    assert!(!focused.is_empty());
    let screenshot_hash = evidence
        .metadata
        .get("screenshot_hash")
        .and_then(|value| value.as_str())
        .unwrap_or("");
    assert_eq!(screenshot_hash.len(), 64);
    let screenshot_ref = evidence
        .content_ref
        .clone()
        .expect("screenshot content_ref");
    assert!(root.join(&screenshot_ref).is_file());
    assert_eq!(evidence.task_id, "task-live");
    assert_eq!(evidence.collector_id, "gui-evidence-collector");

    let verified = engine.verify(&VerificationRequest {
        task_id: "task-live".into(),
        expected_result: "pencere".into(),
        actual_result: "model tamam dedi".into(),
        evidence_ids: vec![evidence.evidence_id.clone()],
        rules: vec![VerificationRule::GuiState {
            expected_window: focused,
        }],
    });
    assert_eq!(verified.status, VerificationStatus::Verified);
    assert!(verified.verified_success);

    let failed = engine.verify(&VerificationRequest {
        task_id: "task-live".into(),
        expected_result: "pencere".into(),
        actual_result: "model tamam dedi".into(),
        evidence_ids: vec![evidence.evidence_id],
        rules: vec![VerificationRule::GuiState {
            expected_window: "definitely-not-a-real-window-title-zz".into(),
        }],
    });
    assert_eq!(failed.status, VerificationStatus::Failed);
    assert!(!failed.verified_success);
}
