use maraton_verification::{
    gui_session_available, sha256_hex, GuiCollectorClient, VerificationEngine, VerificationRequest,
    VerificationRule, VerificationStatus, GUI_COLLECTOR_SOCKET_ENV,
};
use std::fs;
use std::io::ErrorKind;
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

/// Canlı GUI collector testi. Varsayılan `cargo test` bu testi ignored olarak raporlar.
/// GNOME/Wayland canlı doğrulama:
/// `MARATON_GUI_LIVE=1 cargo test -p maraton-verification --test gui_live --offline -- --ignored --nocapture`
#[test]
#[ignore = "canlı GUI testi; SKIPPED/IGNORED. Çalıştırmak için: MARATON_GUI_LIVE=1 cargo test -p maraton-verification --test gui_live --offline -- --ignored --nocapture"]
fn live_gui_observation_binds_window_and_screenshot_or_fails_closed() {
    if std::env::var_os("MARATON_GUI_LIVE").is_none() {
        panic!("canlı GUI testi açık komut olmadan çalıştırılamaz");
    }
    if !gui_session_available() {
        panic!("GUI oturumu yok; canlı GUI testi başarılı sayılamaz");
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
    let _collector_cleanup = CollectorObservationCleanup::from_ref(&screenshot_ref);
    assert_live_screenshot(&root, &screenshot_ref, screenshot_hash);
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

fn assert_live_screenshot(root: &std::path::Path, screenshot_ref: &str, screenshot_hash: &str) {
    if let Some(observation_id) = GuiCollectorClient::parse_collector_ref(screenshot_ref) {
        assert!(
            std::env::var_os(GUI_COLLECTOR_SOCKET_ENV).is_some(),
            "collector:// referansı ayrı UID collector ortamı olmadan üretilemez"
        );
        let client = GuiCollectorClient::from_env()
            .expect("collector ortamı okunmalı")
            .expect("MARATON_GUI_COLLECTOR_SOCKET ayarlı olmalı");
        let bytes = client
            .read_screenshot(observation_id)
            .expect("canlı screenshot ayrı UID collector üzerinden okunmalı");
        assert_eq!(sha256_hex(&bytes), screenshot_hash);
        let local_copy = root
            .join("evidence")
            .join("gui")
            .join(observation_id)
            .join("screenshot.png");
        assert!(
            !local_copy.is_file(),
            "ayrı UID collector aktifken kalıcı screenshot yerel observation dizininde durmamalı"
        );
        if std::path::Path::new("/var/lib/maraton-gui-collector").exists() {
            let err = fs::read_dir("/var/lib/maraton-gui-collector").unwrap_err();
            assert_eq!(err.kind(), ErrorKind::PermissionDenied);
        }
        return;
    }
    assert!(root.join(screenshot_ref).is_file());
}

struct CollectorObservationCleanup {
    observation_id: Option<String>,
}

impl CollectorObservationCleanup {
    fn from_ref(screenshot_ref: &str) -> Self {
        Self {
            observation_id: GuiCollectorClient::parse_collector_ref(screenshot_ref)
                .map(ToOwned::to_owned),
        }
    }
}

impl Drop for CollectorObservationCleanup {
    fn drop(&mut self) {
        let Some(observation_id) = self.observation_id.as_deref() else {
            return;
        };
        if let Ok(Some(client)) = GuiCollectorClient::from_env() {
            let _ = client.delete_observation(observation_id);
        }
    }
}
