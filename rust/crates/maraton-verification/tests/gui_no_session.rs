use maraton_verification::{
    gui_session_available, VerificationEngine, VerificationRequest, VerificationRule,
    VerificationStatus,
};
use std::fs;
use std::path::PathBuf;

fn temp_root(name: &str) -> PathBuf {
    let root = std::env::temp_dir().join(format!(
        "maraton-gui-no-session-{name}-{}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    fs::create_dir_all(root.join("workspace")).unwrap();
    root
}

/// Üretim `collect_gui` GUI oturumu yokken fail-closed kalır.
/// `DISPLAY` ve `WAYLAND_DISPLAY` temizlenerek çalıştırılır:
/// `MARATON_GUI_NO_SESSION=1 cargo test -p maraton-verification --test gui_no_session --offline -- --ignored --nocapture`
#[test]
#[ignore = "GUI oturumu yokken fail-closed; SKIPPED/IGNORED. Çalıştırmak için DISPLAY/WAYLAND_DISPLAY temizlenmeli ve MARATON_GUI_NO_SESSION=1"]
fn live_collect_gui_without_session_fails_closed() {
    if std::env::var_os("MARATON_GUI_NO_SESSION").is_none() {
        panic!("oturumsuz canlı test açık komut olmadan çalıştırılamaz");
    }
    if gui_session_available() {
        panic!("GUI oturumu varken oturumsuz test çalıştırılamaz");
    }
    let root = temp_root("collect");
    let mut engine =
        VerificationEngine::open_production_with_file_scope(&root, &root.join("workspace"))
            .unwrap();
    let err = engine.collect_gui("task-no-session").unwrap_err();
    assert!(
        !root.join("evidence").join("gui").exists(),
        "oturum yokken yerel evidence/gui oluşmamalı: {err}"
    );
    let result = engine.verify(&VerificationRequest {
        task_id: "task-no-session".into(),
        expected_result: "pencere".into(),
        actual_result: "model tamam dedi".into(),
        evidence_ids: vec![],
        rules: vec![VerificationRule::GuiState {
            expected_window: "Maraton".into(),
        }],
    });
    assert_eq!(result.status, VerificationStatus::NotImplemented);
    assert!(!result.verified_success);
}
