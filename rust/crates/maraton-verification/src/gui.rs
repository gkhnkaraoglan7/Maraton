use crate::error::VerificationError;
use crate::hash::sha256_hex;
use chrono::{SecondsFormat, Utc};
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;

pub const GUI_SCREENSHOT_BYTE_LIMIT: usize = 16 * 1024 * 1024;
pub const GUI_EVIDENCE_MAX_AGE_SECS: i64 = 300;
const HELPER_SOURCE: &str = include_str!("../helpers/gui_observe.py");
const PYTHON: &str = "/usr/bin/python3";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GuiObservation {
    pub session_id_hash: String,
    pub collected_at: String,
    pub focused_window: String,
    pub windows: Vec<String>,
    pub ui_elements: Vec<String>,
    pub screenshot_png: Vec<u8>,
    pub observation_ok: bool,
    pub failure_reason: Option<String>,
}

pub trait GuiObserver: Send + Sync {
    fn live_available(&self) -> bool;
    fn observe(&self, screenshot_dir: &Path) -> Result<GuiObservation, VerificationError>;
}

pub struct LiveGuiObserver;

impl LiveGuiObserver {
    pub fn new() -> Self {
        Self
    }
}

impl Default for LiveGuiObserver {
    fn default() -> Self {
        Self::new()
    }
}

impl GuiObserver for LiveGuiObserver {
    fn live_available(&self) -> bool {
        gui_session_available()
    }

    fn observe(&self, screenshot_dir: &Path) -> Result<GuiObservation, VerificationError> {
        if !self.live_available() {
            return Err(VerificationError::NotImplemented);
        }
        fs::create_dir_all(screenshot_dir).map_err(|err| VerificationError::Io(err.to_string()))?;
        let helper = screenshot_dir.join("observe_helper.py");
        fs::write(&helper, HELPER_SOURCE).map_err(|err| VerificationError::Io(err.to_string()))?;
        let output = Command::new(PYTHON)
            .arg(&helper)
            .arg(screenshot_dir)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .output()
            .map_err(|err| VerificationError::Io(err.to_string()))?;
        let _ = fs::remove_file(&helper);
        if !output.status.success() {
            let detail = String::from_utf8_lossy(&output.stdout);
            return Err(VerificationError::Io(format!(
                "GUI gözlemi başarısız: {detail}"
            )));
        }
        let parsed: HelperOutput = serde_json::from_slice(&output.stdout).map_err(|err| {
            VerificationError::Invalid(format!("GUI gözlem çıktısı bozuk: {err}"))
        })?;
        if !parsed.ok {
            return Err(VerificationError::Io(
                parsed
                    .error
                    .unwrap_or_else(|| "GUI gözlemi başarısız".into()),
            ));
        }
        let screenshot_path = parsed
            .screenshot_path
            .map(PathBuf::from)
            .unwrap_or_else(|| screenshot_dir.join("screenshot.png"));
        if !screenshot_path.starts_with(screenshot_dir) {
            return Err(VerificationError::Security(
                "screenshot yolu collector dizini dışında".into(),
            ));
        }
        let screenshot_png =
            fs::read(&screenshot_path).map_err(|err| VerificationError::Io(err.to_string()))?;
        Ok(GuiObservation {
            session_id_hash: session_id_hash(),
            collected_at: Utc::now().to_rfc3339_opts(SecondsFormat::Millis, true),
            focused_window: parsed.focused_window.unwrap_or_default(),
            windows: parsed.windows.unwrap_or_default(),
            ui_elements: parsed.ui_elements.unwrap_or_default(),
            screenshot_png,
            observation_ok: true,
            failure_reason: None,
        })
    }
}

#[derive(Debug, Deserialize)]
struct HelperOutput {
    ok: bool,
    error: Option<String>,
    focused_window: Option<String>,
    windows: Option<Vec<String>>,
    ui_elements: Option<Vec<String>>,
    screenshot_path: Option<String>,
}

#[cfg(any(test, feature = "test-support"))]
#[derive(Clone)]
pub struct FakeGuiObserver {
    observation: Option<GuiObservation>,
    error: Option<String>,
}

#[cfg(any(test, feature = "test-support"))]
impl FakeGuiObserver {
    pub fn ready(observation: GuiObservation) -> Self {
        Self {
            observation: Some(observation),
            error: None,
        }
    }

    pub fn unavailable(reason: impl Into<String>) -> Self {
        Self {
            observation: None,
            error: Some(reason.into()),
        }
    }
}

#[cfg(any(test, feature = "test-support"))]
impl GuiObserver for FakeGuiObserver {
    fn live_available(&self) -> bool {
        self.observation.is_some()
    }

    fn observe(&self, screenshot_dir: &Path) -> Result<GuiObservation, VerificationError> {
        if let Some(reason) = &self.error {
            return Err(VerificationError::Io(reason.clone()));
        }
        let observation = self
            .observation
            .clone()
            .ok_or(VerificationError::NotImplemented)?;
        fs::create_dir_all(screenshot_dir).map_err(|err| VerificationError::Io(err.to_string()))?;
        Ok(observation)
    }
}

pub fn gui_session_available() -> bool {
    std::env::var_os("WAYLAND_DISPLAY").is_some() || std::env::var_os("DISPLAY").is_some()
}

pub fn session_id_hash() -> String {
    let material = format!(
        "{}|{}|{}|{}",
        std::env::var("WAYLAND_DISPLAY").unwrap_or_default(),
        std::env::var("DISPLAY").unwrap_or_default(),
        std::env::var("DBUS_SESSION_BUS_ADDRESS").unwrap_or_default(),
        users_uid()
    );
    sha256_hex(material.as_bytes())
}

fn users_uid() -> String {
    std::env::var("UID").unwrap_or_else(|_| {
        fs::read_to_string("/proc/self/loginuid").unwrap_or_else(|_| "unknown".into())
    })
}

pub fn validate_observation(observation: &GuiObservation) -> Result<(), VerificationError> {
    if !observation.observation_ok {
        return Err(VerificationError::Io(
            observation
                .failure_reason
                .clone()
                .unwrap_or_else(|| "GUI gözlemi başarısız".into()),
        ));
    }
    if observation.session_id_hash.len() != 64
        || !observation
            .session_id_hash
            .chars()
            .all(|ch| ch.is_ascii_hexdigit())
    {
        return Err(VerificationError::Rejected(
            "GUI oturum kimliği geçersiz".into(),
        ));
    }
    if observation.collected_at.trim().is_empty() {
        return Err(VerificationError::Rejected("GUI gözlem zamanı yok".into()));
    }
    if observation.windows.is_empty() || observation.focused_window.trim().is_empty() {
        return Err(VerificationError::Rejected(
            "GUI pencere gözlemi eksik".into(),
        ));
    }
    if observation.screenshot_png.len() < 8
        || observation.screenshot_png[..8] != [0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A]
    {
        return Err(VerificationError::Rejected(
            "GUI screenshot PNG değil".into(),
        ));
    }
    if observation.screenshot_png.len() > GUI_SCREENSHOT_BYTE_LIMIT {
        return Err(VerificationError::Rejected(
            "GUI screenshot boyut sınırını aşıyor".into(),
        ));
    }
    Ok(())
}

pub fn observation_is_stale(collected_at: &str) -> Result<bool, VerificationError> {
    let parsed = chrono::DateTime::parse_from_rfc3339(collected_at)
        .map_err(|_| VerificationError::Rejected("GUI gözlem zamanı geçersiz".into()))?;
    let age = Utc::now().signed_duration_since(parsed.with_timezone(&Utc));
    if age.num_seconds() < -5 {
        return Err(VerificationError::Rejected(
            "GUI gözlem zamanı gelecekte".into(),
        ));
    }
    Ok(age.num_seconds() > GUI_EVIDENCE_MAX_AGE_SECS)
}

pub fn default_observer() -> Arc<dyn GuiObserver> {
    Arc::new(LiveGuiObserver::new())
}
