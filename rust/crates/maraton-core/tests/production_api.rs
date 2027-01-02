use maraton_core::MaratonCore;
use std::fs;
use std::path::PathBuf;
use std::process::Command;

struct TempDir(PathBuf);

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

impl std::ops::Deref for TempDir {
    type Target = PathBuf;

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

fn temp_dir(prefix: &str) -> TempDir {
    let dir = std::env::temp_dir().join(format!(
        "{prefix}-{}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    fs::create_dir_all(&dir).unwrap();
    TempDir(dir)
}

#[test]
fn production_core_uses_only_configured_qwen() {
    let root = temp_dir("maraton-core-prod-qwen");
    let core = MaratonCore::open_configured_with_roots(&root, &root.join("memory")).unwrap();
    assert_eq!(core.model().provider_status().kind, "llama-cpp");
    assert_eq!(core.model().provider_status().model, "Qwen3.5-9B");
    assert!(core.execution_enabled());
}

#[test]
fn production_open_matches_configured_qwen() {
    let root = temp_dir("maraton-core-prod-open");
    let core = MaratonCore::open_with_roots(&root, &root.join("memory")).unwrap();
    assert_eq!(core.model().provider_status().kind, "llama-cpp");
    assert_eq!(core.model().provider_status().model, "Qwen3.5-9B");
}

#[test]
fn production_library_hides_test_injection_api() {
    let crate_root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let probe = temp_dir("maraton-core-prod-probe");
    let target_dir = probe.join("target");
    fs::create_dir_all(probe.join("src")).unwrap();
    fs::write(
        probe.join("Cargo.toml"),
        format!(
            "[package]\nname = \"prod-api-probe\"\nversion = \"0.0.0\"\nedition = \"2021\"\n\n[dependencies]\nmaraton-core = {{ path = \"{}\" }}\nmaraton-model = {{ path = \"{}\" }}\n",
            crate_root.display(),
            crate_root.join("../maraton-model").display()
        ),
    )
    .unwrap();
    fs::copy(
        crate_root.join("../../Cargo.lock"),
        probe.join("Cargo.lock"),
    )
    .unwrap();
    fs::write(
        probe.join("src/lib.rs"),
        r#"
use maraton_core::MaratonCore;
use maraton_model::DisconnectedModelClient;

pub fn probe(core: &mut MaratonCore) {
    let _ = MaratonCore::open_with_model;
    let _ = MaratonCore::open_disconnected;
    let _ = core.set_model(Box::new(DisconnectedModelClient));
    let _ = DisconnectedModelClient;
}
"#,
    )
    .unwrap();
    let output = Command::new("cargo")
        .args([
            "check",
            "--offline",
            "--manifest-path",
            probe.join("Cargo.toml").to_str().unwrap(),
            "--target-dir",
            target_dir.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        !output.status.success(),
        "üretim derlemesi test enjeksiyon API'sini açmamalı:\n{stderr}"
    );
    assert!(
        stderr.contains("open_with_model")
            || stderr.contains("open_disconnected")
            || stderr.contains("set_model")
            || stderr.contains("DisconnectedModelClient"),
        "beklenen API yokluğu hatası görülmedi:\n{stderr}"
    );
}
