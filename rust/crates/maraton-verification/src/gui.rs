use crate::error::VerificationError;
use crate::hash::sha256_hex;
use chrono::{SecondsFormat, Utc};
use serde::{Deserialize, Serialize};
use std::fs::{self, OpenOptions};
use std::io::Read;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

pub const GUI_SCREENSHOT_BYTE_LIMIT: usize = 16 * 1024 * 1024;
pub const GUI_EVIDENCE_MAX_AGE_SECS: i64 = 300;
const HELPER_TIMEOUT: Duration = Duration::from_secs(20);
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
    fn session_binding(&self) -> String;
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

    fn session_binding(&self) -> String {
        session_id_hash()
    }

    fn observe(&self, screenshot_dir: &Path) -> Result<GuiObservation, VerificationError> {
        if !self.live_available() {
            return Err(VerificationError::NotImplemented);
        }
        fs::create_dir_all(screenshot_dir).map_err(|err| VerificationError::Io(err.to_string()))?;
        let helper = screenshot_dir.join("observe_helper.py");
        write_private_file(&helper, HELPER_SOURCE.as_bytes())?;
        let mut child = Command::new(PYTHON)
            .arg(&helper)
            .arg(screenshot_dir)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|err| {
                let _ = fs::remove_file(&helper);
                VerificationError::Io(err.to_string())
            })?;
        let stdout_pipe = child.stdout.take();
        let stderr_pipe = child.stderr.take();
        let stdout_reader = thread::spawn(move || read_pipe(stdout_pipe));
        let stderr_reader = thread::spawn(move || read_pipe(stderr_pipe));
        let started = Instant::now();
        let status = loop {
            match child.try_wait() {
                Ok(Some(status)) => break status,
                Ok(None) if started.elapsed() >= HELPER_TIMEOUT => {
                    let _ = child.kill();
                    let _ = child.wait();
                    let _ = stdout_reader.join();
                    let _ = stderr_reader.join();
                    cleanup_helper_artifacts(screenshot_dir, &helper);
                    return Err(VerificationError::Io(
                        "GUI gözlem yardımcısı zaman aşımına uğradı".into(),
                    ));
                }
                Ok(None) => thread::sleep(Duration::from_millis(40)),
                Err(err) => {
                    let _ = child.kill();
                    let _ = child.wait();
                    let _ = stdout_reader.join();
                    let _ = stderr_reader.join();
                    cleanup_helper_artifacts(screenshot_dir, &helper);
                    return Err(VerificationError::Io(err.to_string()));
                }
            }
        };
        let stdout = stdout_reader.join().unwrap_or_default();
        let _stderr = stderr_reader.join().unwrap_or_default();
        let _ = fs::remove_file(&helper);
        if !status.success() {
            let _ = fs::remove_file(screenshot_dir.join("screenshot.png"));
            return Err(VerificationError::Io(helper_failure_message(&stdout)));
        }
        let parsed: HelperOutput = match serde_json::from_slice(&stdout) {
            Ok(parsed) => parsed,
            Err(_) => {
                let _ = fs::remove_file(screenshot_dir.join("screenshot.png"));
                return Err(VerificationError::Invalid(
                    "GUI gözlem çıktısı bozuk".into(),
                ));
            }
        };
        if !parsed.ok {
            let _ = fs::remove_file(screenshot_dir.join("screenshot.png"));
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
        let screenshot_png = match read_png_nofollow(screenshot_dir, &screenshot_path) {
            Ok(bytes) => bytes,
            Err(error) => {
                let _ = fs::remove_file(screenshot_dir.join("screenshot.png"));
                return Err(error);
            }
        };
        let _ = fs::remove_file(screenshot_dir.join("screenshot.png"));
        let observation = GuiObservation {
            session_id_hash: session_id_hash(),
            collected_at: Utc::now().to_rfc3339_opts(SecondsFormat::Millis, true),
            focused_window: parsed.focused_window.unwrap_or_default(),
            windows: parsed.windows.unwrap_or_default(),
            ui_elements: parsed.ui_elements.unwrap_or_default(),
            screenshot_png,
            observation_ok: true,
            failure_reason: None,
        };
        validate_observation(&observation)?;
        Ok(observation)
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
    session_binding: String,
}

#[cfg(any(test, feature = "test-support"))]
impl FakeGuiObserver {
    pub fn ready(observation: GuiObservation) -> Self {
        let session_binding = observation.session_id_hash.clone();
        Self {
            observation: Some(observation),
            error: None,
            session_binding,
        }
    }

    pub fn unavailable(reason: impl Into<String>) -> Self {
        Self {
            observation: None,
            error: Some(reason.into()),
            session_binding: String::new(),
        }
    }

    pub fn with_session(mut self, session_binding: impl Into<String>) -> Self {
        self.session_binding = session_binding.into();
        self
    }
}

#[cfg(any(test, feature = "test-support"))]
impl GuiObserver for FakeGuiObserver {
    fn live_available(&self) -> bool {
        self.observation.is_some()
    }

    fn session_binding(&self) -> String {
        self.session_binding.clone()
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
        current_uid()
    );
    sha256_hex(material.as_bytes())
}

fn current_uid() -> u32 {
    fs::metadata("/proc/self")
        .map(|meta| meta.uid())
        .unwrap_or(u32::MAX)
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
    observation_is_stale(&observation.collected_at)?;
    if observation.windows.is_empty() || observation.focused_window.trim().is_empty() {
        return Err(VerificationError::Rejected(
            "GUI pencere gözlemi eksik".into(),
        ));
    }
    validate_png_bytes(&observation.screenshot_png)?;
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

pub fn validate_png_bytes(bytes: &[u8]) -> Result<(), VerificationError> {
    if bytes.len() < 8 || bytes[..8] != [0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A] {
        return Err(VerificationError::Rejected(
            "GUI screenshot PNG değil".into(),
        ));
    }
    if bytes.len() > GUI_SCREENSHOT_BYTE_LIMIT {
        return Err(VerificationError::Rejected(
            "GUI screenshot boyut sınırını aşıyor".into(),
        ));
    }
    Ok(())
}

pub fn read_png_nofollow(scope_dir: &Path, candidate: &Path) -> Result<Vec<u8>, VerificationError> {
    let scope = scope_dir
        .canonicalize()
        .map_err(|err| VerificationError::Io(err.to_string()))?;
    let meta = fs::symlink_metadata(candidate)
        .map_err(|_| VerificationError::Rejected("GUI screenshot dosyası yok".into()))?;
    if meta.file_type().is_symlink() {
        return Err(VerificationError::Security(
            "GUI screenshot symlink reddedildi".into(),
        ));
    }
    if !meta.file_type().is_file() {
        return Err(VerificationError::Rejected(
            "GUI screenshot düzenli dosya değil".into(),
        ));
    }
    let mut file = OpenOptions::new()
        .read(true)
        .custom_flags(libc_o_nofollow())
        .open(candidate)
        .map_err(|err| {
            if err.raw_os_error() == Some(libc_e_loop()) {
                VerificationError::Security("GUI screenshot symlink reddedildi".into())
            } else {
                VerificationError::Io(err.to_string())
            }
        })?;
    let opened = file
        .metadata()
        .map_err(|err| VerificationError::Io(err.to_string()))?;
    if !opened.is_file() {
        return Err(VerificationError::Rejected(
            "GUI screenshot düzenli dosya değil".into(),
        ));
    }
    let canonical = candidate
        .canonicalize()
        .map_err(|err| VerificationError::Io(err.to_string()))?;
    if !canonical.starts_with(&scope) {
        return Err(VerificationError::Security(
            "screenshot yolu collector dizini dışında".into(),
        ));
    }
    if opened.len() as usize > GUI_SCREENSHOT_BYTE_LIMIT {
        return Err(VerificationError::Rejected(
            "GUI screenshot boyut sınırını aşıyor".into(),
        ));
    }
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes)
        .map_err(|err| VerificationError::Io(err.to_string()))?;
    validate_png_bytes(&bytes)?;
    Ok(bytes)
}

fn libc_o_nofollow() -> i32 {
    0o400000
}

fn libc_e_loop() -> i32 {
    40
}

fn read_pipe(pipe: Option<impl Read>) -> Vec<u8> {
    let mut bytes = Vec::new();
    if let Some(mut pipe) = pipe {
        let _ = pipe.read_to_end(&mut bytes);
    }
    bytes
}

fn cleanup_helper_artifacts(screenshot_dir: &Path, helper: &Path) {
    let _ = fs::remove_file(helper);
    let _ = fs::remove_file(screenshot_dir.join("screenshot.png"));
}

fn write_private_file(path: &Path, bytes: &[u8]) -> Result<(), VerificationError> {
    fs::write(path, bytes).map_err(|err| VerificationError::Io(err.to_string()))?;
    let mut permissions = fs::metadata(path)
        .map_err(|err| VerificationError::Io(err.to_string()))?
        .permissions();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        permissions.set_mode(0o600);
        fs::set_permissions(path, permissions)
            .map_err(|err| VerificationError::Io(err.to_string()))?;
    }
    Ok(())
}

fn helper_failure_message(stdout: &[u8]) -> String {
    if let Ok(parsed) = serde_json::from_slice::<HelperOutput>(stdout) {
        if let Some(error) = parsed.error.filter(|value| !value.trim().is_empty()) {
            return format!("GUI gözlemi başarısız: {error}");
        }
    }
    "GUI gözlemi başarısız".into()
}

pub fn default_observer() -> Arc<dyn GuiObserver> {
    Arc::new(LiveGuiObserver::new())
}
