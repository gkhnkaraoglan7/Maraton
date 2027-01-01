use crate::error::VerificationError;
use crate::hash::sha256_hex;
use chrono::{SecondsFormat, Utc};
use serde::{Deserialize, Serialize};
use std::ffi::CString;
use std::fs::{self, File};
use std::io::{Read, Seek, SeekFrom, Write};
use std::os::fd::{AsRawFd, FromRawFd};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

pub const GUI_SCREENSHOT_BYTE_LIMIT: usize = 16 * 1024 * 1024;
pub const GUI_EVIDENCE_MAX_AGE_SECS: i64 = 300;
pub(crate) const GUI_CAPTURE_NAME: &str = "capture.png";
pub(crate) const GUI_HELPER_NAME: &str = "observe_helper.py";
pub(crate) const GUI_SCREENSHOT_NAME: &str = "screenshot.png";
const HELPER_TIMEOUT: Duration = Duration::from_secs(20);
const HELPER_SOURCE: &str = include_str!("../helpers/gui_observe.py");
const PYTHON: &str = "/usr/bin/python3";
const DIR_MODE: u32 = 0o700;
const FILE_MODE: u32 = 0o600;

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
    fn observe(
        &self,
        screenshot_dir: &Path,
        observation_id: &str,
    ) -> Result<GuiObservation, VerificationError>;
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

    fn observe(
        &self,
        screenshot_dir: &Path,
        observation_id: &str,
    ) -> Result<GuiObservation, VerificationError> {
        if !self.live_available() {
            return Err(VerificationError::NotImplemented);
        }
        observe_via_helper(screenshot_dir, observation_id)
    }
}

#[cfg(any(test, feature = "test-support"))]
#[derive(Default)]
pub struct HelperLaunchObserver;

#[cfg(any(test, feature = "test-support"))]
impl GuiObserver for HelperLaunchObserver {
    fn live_available(&self) -> bool {
        true
    }

    fn session_binding(&self) -> String {
        session_id_hash()
    }

    fn observe(
        &self,
        screenshot_dir: &Path,
        observation_id: &str,
    ) -> Result<GuiObservation, VerificationError> {
        observe_via_helper(screenshot_dir, observation_id)
    }
}

fn observe_via_helper(
    workspace_dir: &Path,
    observation_id: &str,
) -> Result<GuiObservation, VerificationError> {
    validate_observation_id(observation_id)?;
    let workspace = ObservationWorkspace::attach(workspace_dir, observation_id)?;
    let mut capture = workspace.create_private_file(GUI_CAPTURE_NAME, b"")?;
    match observe_via_owned_capture(&workspace, observation_id, &mut capture) {
        Ok(observation) => {
            capture.cleanup_now()?;
            Ok(observation)
        }
        Err(error) => match capture.cleanup_now() {
            Ok(()) => Err(error),
            Err(cleanup) => Err(VerificationError::Io(format!(
                "{error}; GUI capture temizlenemedi: {cleanup}"
            ))),
        },
    }
}

fn observe_via_owned_capture(
    workspace: &ObservationWorkspace,
    observation_id: &str,
    capture: &mut ExclusiveFile,
) -> Result<GuiObservation, VerificationError> {
    let mut helper = workspace.create_private_file(GUI_HELPER_NAME, HELPER_SOURCE.as_bytes())?;
    keep_fd_inheritable(&helper.file)?;
    keep_fd_inheritable(capture.file())?;
    let helper_fd = helper.file.as_raw_fd();
    let capture_fd = capture.file().as_raw_fd();
    let mut child = Command::new(PYTHON)
        .arg(format!("/proc/self/fd/{helper_fd}"))
        .arg(observation_id)
        .arg(format!("/proc/self/fd/{capture_fd}"))
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|_| VerificationError::Io("GUI gözlem yardımcısı başlatılamadı".into()))?;
    if restore_fd_cloexec(&helper.file).is_err() || restore_fd_cloexec(capture.file()).is_err() {
        let _ = child.kill();
        let _ = child.wait();
        helper.cleanup_now()?;
        return Err(VerificationError::Io("helper fd kapatılamadı".into()));
    }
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
                helper.cleanup_now()?;
                return Err(VerificationError::Io(
                    "GUI gözlem yardımcısı zaman aşımına uğradı".into(),
                ));
            }
            Ok(None) => thread::sleep(Duration::from_millis(40)),
            Err(_) => {
                let _ = child.kill();
                let _ = child.wait();
                let _ = stdout_reader.join();
                let _ = stderr_reader.join();
                helper.cleanup_now()?;
                return Err(VerificationError::Io(
                    "GUI gözlem yardımcısı beklenemedi".into(),
                ));
            }
        }
    };
    let stdout = stdout_reader.join().unwrap_or_default();
    let _stderr = stderr_reader.join().unwrap_or_default();
    helper.cleanup_now()?;
    if !status.success() {
        return Err(VerificationError::Io(helper_failure_message(&stdout)));
    }
    let parsed: HelperOutput = serde_json::from_slice(&stdout)
        .map_err(|_| VerificationError::Invalid("GUI gözlem çıktısı bozuk".into()))?;
    if !parsed.ok {
        return Err(VerificationError::Io(
            parsed
                .error
                .unwrap_or_else(|| "GUI gözlemi başarısız".into()),
        ));
    }
    if parsed.observation_id.as_deref() != Some(observation_id) {
        return Err(VerificationError::Security(
            "helper observation kimliği eşleşmiyor".into(),
        ));
    }
    match parsed.screenshot_name.as_deref() {
        Some(GUI_CAPTURE_NAME) => {}
        _ => {
            return Err(VerificationError::Security(
                "helper screenshot adı geçersiz".into(),
            ));
        }
    }
    validate_helper_capture_name(workspace.path(), observation_id)?;
    validate_owned_capture_identity(workspace, capture.file())?;
    let screenshot_png = read_png_from_owned_file(capture.file_mut())?;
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

const MEMFD_REQUIRED_SEALS: i32 =
    libc::F_SEAL_WRITE | libc::F_SEAL_GROW | libc::F_SEAL_SHRINK | libc::F_SEAL_SEAL;

fn create_private_memfd(label: &str, bytes: &[u8]) -> Result<File, VerificationError> {
    let name = c_name(label)?;
    let fd =
        unsafe { libc::memfd_create(name.as_ptr(), libc::MFD_CLOEXEC | libc::MFD_ALLOW_SEALING) };
    if fd < 0 {
        return Err(VerificationError::Io("memfd oluşturulamadı".into()));
    }
    let mut file = unsafe { File::from_raw_fd(fd) };
    fchmod_file(&file, FILE_MODE)?;
    if !bytes.is_empty() {
        file.write_all(bytes)
            .map_err(|_| VerificationError::Io("memfd yazılamadı".into()))?;
        file.seek(SeekFrom::Start(0))
            .map_err(|_| VerificationError::Io("memfd konumlandırılamadı".into()))?;
    }
    Ok(file)
}

fn memfd_seals(file: &File) -> Result<i32, VerificationError> {
    let seals = unsafe { libc::fcntl(file.as_raw_fd(), libc::F_GET_SEALS) };
    if seals < 0 {
        return Err(VerificationError::Security(
            "GUI memfd seal durumu okunamadı".into(),
        ));
    }
    Ok(seals)
}

fn seal_capture_memfd(file: &File) -> Result<(), VerificationError> {
    if !fd_is_anonymous_memfd(file) {
        return Err(VerificationError::Security(
            "GUI capture anonim memfd değil".into(),
        ));
    }
    for seal in [
        libc::F_SEAL_WRITE,
        libc::F_SEAL_GROW,
        libc::F_SEAL_SHRINK,
        libc::F_SEAL_SEAL,
    ] {
        let rc = unsafe { libc::fcntl(file.as_raw_fd(), libc::F_ADD_SEALS, seal) };
        if rc < 0 {
            return Err(VerificationError::Security(
                "GUI memfd mühürlenemedi".into(),
            ));
        }
    }
    let seals = memfd_seals(file)?;
    if seals & MEMFD_REQUIRED_SEALS != MEMFD_REQUIRED_SEALS {
        return Err(VerificationError::Security(
            "GUI memfd beklenen seal kümesine sahip değil".into(),
        ));
    }
    Ok(())
}

fn memfd_has_required_seals(file: &File) -> bool {
    memfd_seals(file)
        .ok()
        .is_some_and(|seals| seals & MEMFD_REQUIRED_SEALS == MEMFD_REQUIRED_SEALS)
}

/// Execute the read-only Python GUI observer using anonymous `memfd` descriptors
/// for both the helper script and the capture buffer so no observation files are
/// created on disk.
pub(crate) fn observe_via_memfd(observation_id: &str) -> Result<GuiObservation, VerificationError> {
    validate_observation_id(observation_id)?;
    if !gui_session_available() {
        return Err(VerificationError::NotImplemented);
    }
    let helper = create_private_memfd("maraton-gui-helper", HELPER_SOURCE.as_bytes())?;
    seal_capture_memfd(&helper)?;
    let mut capture = create_private_memfd("maraton-gui-capture", b"")?;
    keep_fd_inheritable(&helper)?;
    keep_fd_inheritable(&capture)?;
    let helper_fd = helper.as_raw_fd();
    let capture_fd = capture.as_raw_fd();
    let mut child = Command::new(PYTHON)
        .arg(format!("/proc/self/fd/{helper_fd}"))
        .arg(observation_id)
        .arg(format!("/proc/self/fd/{capture_fd}"))
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|_| VerificationError::Io("GUI gözlem yardımcısı başlatılamadı".into()))?;
    if restore_fd_cloexec(&helper).is_err() || restore_fd_cloexec(&capture).is_err() {
        let _ = child.kill();
        let _ = child.wait();
        return Err(VerificationError::Io("helper fd kapatılamadı".into()));
    }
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
                return Err(VerificationError::Io(
                    "GUI gözlem yardımcısı zaman aşımına uğradı".into(),
                ));
            }
            Ok(None) => thread::sleep(Duration::from_millis(40)),
            Err(_) => {
                let _ = child.kill();
                let _ = child.wait();
                let _ = stdout_reader.join();
                let _ = stderr_reader.join();
                return Err(VerificationError::Io(
                    "GUI gözlem yardımcısı beklenemedi".into(),
                ));
            }
        }
    };
    let stdout = stdout_reader.join().unwrap_or_default();
    let _stderr = stderr_reader.join().unwrap_or_default();
    if !status.success() {
        return Err(VerificationError::Io(helper_failure_message(&stdout)));
    }
    let parsed: HelperOutput = serde_json::from_slice(&stdout)
        .map_err(|_| VerificationError::Invalid("GUI gözlem çıktısı bozuk".into()))?;
    if !parsed.ok {
        return Err(VerificationError::Io(
            parsed
                .error
                .unwrap_or_else(|| "GUI gözlemi başarısız".into()),
        ));
    }
    if parsed.observation_id.as_deref() != Some(observation_id) {
        return Err(VerificationError::Security(
            "helper observation kimliği eşleşmiyor".into(),
        ));
    }
    if parsed.screenshot_name.as_deref() != Some(GUI_CAPTURE_NAME) {
        return Err(VerificationError::Security(
            "helper screenshot adı geçersiz".into(),
        ));
    }
    seal_capture_memfd(&capture)?;
    let screenshot_png = read_png_from_owned_file(&mut capture)?;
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

#[derive(Debug, Deserialize)]
struct HelperOutput {
    ok: bool,
    error: Option<String>,
    focused_window: Option<String>,
    windows: Option<Vec<String>>,
    ui_elements: Option<Vec<String>>,
    screenshot_name: Option<String>,
    observation_id: Option<String>,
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

    pub fn failing(reason: impl Into<String>) -> Self {
        Self {
            observation: Some(GuiObservation {
                session_id_hash: sha256_hex(b"test-session"),
                collected_at: String::new(),
                focused_window: String::new(),
                windows: Vec::new(),
                ui_elements: Vec::new(),
                screenshot_png: Vec::new(),
                observation_ok: false,
                failure_reason: None,
            }),
            error: Some(reason.into()),
            session_binding: sha256_hex(b"test-session"),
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

    fn observe(
        &self,
        screenshot_dir: &Path,
        observation_id: &str,
    ) -> Result<GuiObservation, VerificationError> {
        validate_observation_id(observation_id)?;
        ObservationWorkspace::attach(screenshot_dir, observation_id)?;
        if let Some(reason) = &self.error {
            return Err(VerificationError::Io(reason.clone()));
        }
        self.observation
            .clone()
            .ok_or(VerificationError::NotImplemented)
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
    unsafe { libc::getuid() }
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
    let observation_id = candidate
        .parent()
        .and_then(|parent| parent.file_name())
        .and_then(|name| name.to_str())
        .ok_or_else(|| VerificationError::Security("GUI screenshot yolu geçersiz".into()))?;
    if candidate.file_name().and_then(|name| name.to_str()) != Some(GUI_SCREENSHOT_NAME) {
        return Err(VerificationError::Security(
            "GUI screenshot yolu geçersiz".into(),
        ));
    }
    read_gui_screenshot(scope_dir, observation_id)
}

pub(crate) fn read_gui_screenshot(
    gui_dir: &Path,
    observation_id: &str,
) -> Result<Vec<u8>, VerificationError> {
    validate_observation_id(observation_id)?;
    let parent = open_verified_private_dir(gui_dir)?;
    let workspace = open_child_private_dir(&parent, observation_id)?;
    let mut file = open_child_private_file(&workspace, GUI_SCREENSHOT_NAME)?;
    read_png_from_owned_file(&mut file)
}

fn fd_is_anonymous_memfd(file: &File) -> bool {
    fs::read_link(format!("/proc/self/fd/{}", file.as_raw_fd()))
        .ok()
        .is_some_and(|target| target.to_string_lossy().starts_with("/memfd:"))
}

fn capture_link_count_ok(file: &File, opened: &fs::Metadata) -> bool {
    if !opened.is_file() {
        return false;
    }
    if fd_is_anonymous_memfd(file) {
        opened.nlink() == 0 && memfd_has_required_seals(file)
    } else {
        opened.nlink() == 1
    }
}

fn read_png_from_owned_file(file: &mut File) -> Result<Vec<u8>, VerificationError> {
    let opened = file
        .metadata()
        .map_err(|_| VerificationError::Io("GUI capture doğrulanamadı".into()))?;
    if !capture_link_count_ok(file, &opened) {
        return Err(VerificationError::Security(
            "GUI capture düzenli tek bağlantılı dosya değil".into(),
        ));
    }
    if opened.uid() != current_uid() || (opened.mode() & 0o777) != FILE_MODE {
        return Err(VerificationError::Security(
            "GUI capture sahipliği veya izni geçersiz".into(),
        ));
    }
    if opened.len() as usize > GUI_SCREENSHOT_BYTE_LIMIT {
        return Err(VerificationError::Rejected(
            "GUI screenshot boyut sınırını aşıyor".into(),
        ));
    }
    file.seek(SeekFrom::Start(0))
        .map_err(|_| VerificationError::Io("GUI capture okunamadı".into()))?;
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes)
        .map_err(|_| VerificationError::Io("GUI capture okunamadı".into()))?;
    validate_png_bytes(&bytes)?;
    Ok(bytes)
}

fn validate_owned_capture_identity(
    workspace: &ObservationWorkspace,
    file: &File,
) -> Result<(), VerificationError> {
    let opened = file
        .metadata()
        .map_err(|_| VerificationError::Io("GUI capture doğrulanamadı".into()))?;
    let named = fstatat_nofollow(workspace.dir.as_raw_fd(), GUI_CAPTURE_NAME)?;
    if (named.st_mode & libc::S_IFMT) == libc::S_IFLNK {
        return Err(VerificationError::Security(
            "capture symlink reddedildi".into(),
        ));
    }
    if named.st_dev != opened.dev() || named.st_ino != opened.ino() {
        return Err(VerificationError::Security(
            "capture dosyası sahipliği değişti".into(),
        ));
    }
    if !opened.is_file() || opened.nlink() != 1 {
        return Err(VerificationError::Security(
            "capture düzenli tek bağlantılı dosya değil".into(),
        ));
    }
    Ok(())
}

fn read_pipe(pipe: Option<impl Read>) -> Vec<u8> {
    let mut bytes = Vec::new();
    if let Some(mut pipe) = pipe {
        let _ = pipe.read_to_end(&mut bytes);
    }
    bytes
}

fn c_name(name: &str) -> Result<CString, VerificationError> {
    if name.is_empty() || name.contains('/') || name.contains('\0') {
        return Err(VerificationError::Security("dosya adı geçersiz".into()));
    }
    CString::new(name).map_err(|_| VerificationError::Security("dosya adı geçersiz".into()))
}

fn c_path(path: &Path) -> Result<CString, VerificationError> {
    CString::new(path.as_os_str().as_bytes())
        .map_err(|_| VerificationError::Security("dosya yolu geçersiz".into()))
}

fn open_dir_nofollow(path: &Path) -> Result<File, VerificationError> {
    let path_c = c_path(path)?;
    let flags = libc::O_RDONLY | libc::O_DIRECTORY | libc::O_CLOEXEC | libc::O_NOFOLLOW;
    let fd = unsafe { libc::open(path_c.as_ptr(), flags) };
    if fd < 0 {
        let err = std::io::Error::last_os_error();
        if err.raw_os_error() == Some(libc::ELOOP) || err.raw_os_error() == Some(libc::ENOTDIR) {
            return Err(VerificationError::Security(
                "GUI dizini symlink veya dizin değil".into(),
            ));
        }
        return Err(VerificationError::Io("GUI dizini açılamadı".into()));
    }
    Ok(unsafe { File::from_raw_fd(fd) })
}

fn fstat_fd(file: &File) -> Result<libc::stat, VerificationError> {
    let mut stat = unsafe { std::mem::zeroed::<libc::stat>() };
    let rc = unsafe { libc::fstat(file.as_raw_fd(), &mut stat) };
    if rc != 0 {
        return Err(VerificationError::Io("GUI dosya kimliği okunamadı".into()));
    }
    Ok(stat)
}

fn fstatat_nofollow(dirfd: i32, name: &str) -> Result<libc::stat, VerificationError> {
    let name_c = c_name(name)?;
    let mut stat = unsafe { std::mem::zeroed::<libc::stat>() };
    let rc = unsafe { libc::fstatat(dirfd, name_c.as_ptr(), &mut stat, libc::AT_SYMLINK_NOFOLLOW) };
    if rc != 0 {
        let err = std::io::Error::last_os_error();
        if err.raw_os_error() == Some(libc::ENOENT) {
            return Err(VerificationError::Rejected("GUI dosyası yok".into()));
        }
        return Err(VerificationError::Io("GUI dizin girdisi okunamadı".into()));
    }
    Ok(stat)
}

fn verify_private_dir_stat(stat: &libc::stat) -> Result<(), VerificationError> {
    if (stat.st_mode & libc::S_IFMT) != libc::S_IFDIR {
        return Err(VerificationError::Security(
            "GUI yolu normal dizin değil".into(),
        ));
    }
    if stat.st_uid != current_uid() {
        return Err(VerificationError::Security(
            "GUI dizini collector kullanıcısına ait değil".into(),
        ));
    }
    if (stat.st_mode & 0o777) != DIR_MODE {
        return Err(VerificationError::Security(
            "GUI dizini izni 0700 değil".into(),
        ));
    }
    Ok(())
}

fn fchmod_file(file: &File, mode: u32) -> Result<(), VerificationError> {
    let rc = unsafe { libc::fchmod(file.as_raw_fd(), mode as libc::mode_t) };
    if rc != 0 {
        return Err(VerificationError::Io("GUI izni ayarlanamadı".into()));
    }
    Ok(())
}

fn mkdir_if_missing(path: &Path) -> Result<(), VerificationError> {
    let path_c = c_path(path)?;
    let rc = unsafe { libc::mkdir(path_c.as_ptr(), DIR_MODE as libc::mode_t) };
    if rc == 0 {
        return Ok(());
    }
    let err = std::io::Error::last_os_error();
    if err.raw_os_error() == Some(libc::EEXIST) {
        return Ok(());
    }
    Err(VerificationError::Io("GUI dizini oluşturulamadı".into()))
}

fn path_exists_nofollow(path: &Path) -> Result<bool, VerificationError> {
    match fs::symlink_metadata(path) {
        Ok(_) => Ok(true),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(_) => Err(VerificationError::Io("GUI dizin durumu okunamadı".into())),
    }
}

fn create_owned_private_dir(path: &Path) -> Result<File, VerificationError> {
    mkdir_if_missing(path)?;
    let dir = open_dir_nofollow(path)?;
    let stat = fstat_fd(&dir)?;
    if stat.st_uid != current_uid() {
        return Err(VerificationError::Security(
            "GUI dizini collector kullanıcısına ait değil".into(),
        ));
    }
    fchmod_file(&dir, DIR_MODE)?;
    verify_private_dir_stat(&fstat_fd(&dir)?)?;
    Ok(dir)
}

fn tighten_owned_parent_dir(path: &Path) -> Result<File, VerificationError> {
    if !path_exists_nofollow(path)? {
        return create_owned_private_dir(path);
    }
    let dir = open_dir_nofollow(path)?;
    let stat = fstat_fd(&dir)?;
    if (stat.st_mode & libc::S_IFMT) != libc::S_IFDIR {
        return Err(VerificationError::Security(
            "GUI yolu normal dizin değil".into(),
        ));
    }
    if stat.st_uid != current_uid() {
        return Err(VerificationError::Security(
            "GUI dizini collector kullanıcısına ait değil".into(),
        ));
    }
    if (stat.st_mode & 0o077) != 0 {
        fchmod_file(&dir, DIR_MODE)?;
    }
    verify_private_dir_stat(&fstat_fd(&dir)?)?;
    Ok(dir)
}

fn require_existing_private_dir(path: &Path) -> Result<File, VerificationError> {
    open_verified_private_dir(path)
}

pub(crate) fn prepare_gui_parent(gui_dir: &Path) -> Result<(), VerificationError> {
    let evidence = gui_dir
        .parent()
        .ok_or_else(|| VerificationError::Security("GUI üst dizini yok".into()))?;
    let _ = tighten_owned_parent_dir(evidence)?;
    if path_exists_nofollow(gui_dir)? {
        let _ = require_existing_private_dir(gui_dir)?;
    } else {
        let _ = create_owned_private_dir(gui_dir)?;
    }
    Ok(())
}

fn open_verified_private_dir(path: &Path) -> Result<File, VerificationError> {
    let dir = open_dir_nofollow(path)?;
    verify_private_dir_stat(&fstat_fd(&dir)?)?;
    Ok(dir)
}

fn open_child_private_dir(parent: &File, name: &str) -> Result<File, VerificationError> {
    let name_c = c_name(name)?;
    let flags = libc::O_RDONLY | libc::O_DIRECTORY | libc::O_CLOEXEC | libc::O_NOFOLLOW;
    let fd = unsafe { libc::openat(parent.as_raw_fd(), name_c.as_ptr(), flags) };
    if fd < 0 {
        let err = std::io::Error::last_os_error();
        if err.raw_os_error() == Some(libc::ELOOP) || err.raw_os_error() == Some(libc::ENOTDIR) {
            return Err(VerificationError::Security(
                "observation dizini symlink veya dizin değil".into(),
            ));
        }
        return Err(VerificationError::Io("observation dizini açılamadı".into()));
    }
    let dir = unsafe { File::from_raw_fd(fd) };
    verify_private_dir_stat(&fstat_fd(&dir)?)?;
    Ok(dir)
}

fn open_child_private_file(dir: &File, name: &str) -> Result<File, VerificationError> {
    let name_c = c_name(name)?;
    let flags = libc::O_RDONLY | libc::O_CLOEXEC | libc::O_NOFOLLOW;
    let fd = unsafe { libc::openat(dir.as_raw_fd(), name_c.as_ptr(), flags) };
    if fd < 0 {
        let err = std::io::Error::last_os_error();
        if err.raw_os_error() == Some(libc::ELOOP) {
            return Err(VerificationError::Security(
                "GUI screenshot symlink reddedildi".into(),
            ));
        }
        return Err(VerificationError::Rejected(
            "GUI screenshot dosyası yok".into(),
        ));
    }
    let file = unsafe { File::from_raw_fd(fd) };
    let opened = file
        .metadata()
        .map_err(|_| VerificationError::Io("GUI screenshot doğrulanamadı".into()))?;
    if !opened.is_file() || opened.nlink() != 1 {
        return Err(VerificationError::Security(
            "GUI screenshot düzenli tek bağlantılı dosya değil".into(),
        ));
    }
    Ok(file)
}

#[derive(Debug)]
pub(crate) struct ObservationWorkspace {
    parent: File,
    dir: File,
    path: PathBuf,
    name: CString,
    dev: u64,
    ino: u64,
    keep: bool,
}

impl ObservationWorkspace {
    pub(crate) fn create(gui_dir: &Path, observation_id: &str) -> Result<Self, VerificationError> {
        validate_observation_id(observation_id)?;
        prepare_gui_parent(gui_dir)?;
        let parent = open_verified_private_dir(gui_dir)?;
        let name = c_name(observation_id)?;
        let rc =
            unsafe { libc::mkdirat(parent.as_raw_fd(), name.as_ptr(), DIR_MODE as libc::mode_t) };
        if rc != 0 {
            let err = std::io::Error::last_os_error();
            if err.raw_os_error() == Some(libc::EEXIST) {
                return Err(VerificationError::Security(
                    "observation dizini zaten var".into(),
                ));
            }
            return Err(VerificationError::Io(
                "observation dizini oluşturulamadı".into(),
            ));
        }
        let dir = match open_child_private_dir_unverified_mode(&parent, observation_id) {
            Ok(dir) => dir,
            Err(error) => {
                return Err(combine_create_abort(error, &parent, &name));
            }
        };
        if let Err(error) = fchmod_file(&dir, DIR_MODE) {
            return Err(combine_create_abort(error, &parent, &name));
        }
        let stat = match fstat_fd(&dir) {
            Ok(stat) => stat,
            Err(error) => {
                return Err(combine_create_abort(error, &parent, &name));
            }
        };
        if let Err(error) = verify_private_dir_stat(&stat) {
            return Err(combine_create_abort(error, &parent, &name));
        }
        Ok(Self {
            parent,
            dir,
            path: gui_dir.join(observation_id),
            name,
            dev: stat.st_dev,
            ino: stat.st_ino,
            keep: false,
        })
    }

    pub(crate) fn attach(
        workspace_dir: &Path,
        observation_id: &str,
    ) -> Result<Self, VerificationError> {
        validate_observation_id(observation_id)?;
        let parent_path = workspace_dir
            .parent()
            .ok_or_else(|| VerificationError::Security("observation üst dizini yok".into()))?;
        if workspace_dir.file_name().and_then(|name| name.to_str()) != Some(observation_id) {
            return Err(VerificationError::Security(
                "observation dizini kimlikle eşleşmiyor".into(),
            ));
        }
        let parent = open_verified_private_dir(parent_path)?;
        let dir = open_child_private_dir(&parent, observation_id)?;
        let stat = fstat_fd(&dir)?;
        Ok(Self {
            parent,
            dir,
            path: workspace_dir.to_path_buf(),
            name: c_name(observation_id)?,
            dev: stat.st_dev,
            ino: stat.st_ino,
            keep: true,
        })
    }

    pub(crate) fn path(&self) -> &Path {
        &self.path
    }

    pub(crate) fn screenshot_ref(observation_id: &str) -> String {
        format!("evidence/gui/{observation_id}/{GUI_SCREENSHOT_NAME}")
    }

    pub(crate) fn create_private_file(
        &self,
        name: &str,
        bytes: &[u8],
    ) -> Result<ExclusiveFile, VerificationError> {
        self.verify_still_owned()?;
        write_exclusive_at(&self.dir, name, bytes)
    }

    pub(crate) fn keep(&mut self) {
        self.keep = true;
    }

    pub(crate) fn cleanup_all(&mut self) -> Result<(), VerificationError> {
        if self.keep {
            return Ok(());
        }
        self.verify_still_owned()?;
        for name in [GUI_CAPTURE_NAME, GUI_HELPER_NAME, GUI_SCREENSHOT_NAME] {
            cleanup_named_regular_file(&self.dir, name)?;
        }
        self.remove_dir()
    }

    fn verify_still_owned(&self) -> Result<(), VerificationError> {
        let opened = fstat_fd(&self.dir)?;
        verify_private_dir_stat(&opened)?;
        if opened.st_dev != self.dev || opened.st_ino != self.ino {
            return Err(VerificationError::Security(
                "observation dizini kimliği değişti".into(),
            ));
        }
        let named =
            match fstatat_nofollow(self.parent.as_raw_fd(), self.name.to_str().unwrap_or("")) {
                Ok(stat) => stat,
                Err(_) => {
                    return Err(VerificationError::Security(
                        "observation dizini artık yok veya değişti".into(),
                    ));
                }
            };
        if (named.st_mode & libc::S_IFMT) == libc::S_IFLNK {
            return Err(VerificationError::Security(
                "observation dizini symlink haline geldi".into(),
            ));
        }
        if (named.st_mode & libc::S_IFMT) != libc::S_IFDIR
            || named.st_dev != self.dev
            || named.st_ino != self.ino
        {
            return Err(VerificationError::Security(
                "observation dizini değiştirildi".into(),
            ));
        }
        Ok(())
    }

    fn remove_dir(&mut self) -> Result<(), VerificationError> {
        self.verify_still_owned()?;
        let rc = unsafe {
            libc::unlinkat(
                self.parent.as_raw_fd(),
                self.name.as_ptr(),
                libc::AT_REMOVEDIR,
            )
        };
        if rc != 0 {
            let err = std::io::Error::last_os_error();
            if err.raw_os_error() == Some(libc::ENOENT) {
                self.keep = true;
                return Ok(());
            }
            return Err(VerificationError::Io(
                "observation dizini temizlenemedi".into(),
            ));
        }
        self.keep = true;
        Ok(())
    }
}

fn open_child_private_dir_unverified_mode(
    parent: &File,
    name: &str,
) -> Result<File, VerificationError> {
    let name_c = c_name(name)?;
    let flags = libc::O_RDONLY | libc::O_DIRECTORY | libc::O_CLOEXEC | libc::O_NOFOLLOW;
    let fd = unsafe { libc::openat(parent.as_raw_fd(), name_c.as_ptr(), flags) };
    if fd < 0 {
        return Err(VerificationError::Io("observation dizini açılamadı".into()));
    }
    Ok(unsafe { File::from_raw_fd(fd) })
}

impl Drop for ObservationWorkspace {
    fn drop(&mut self) {
        if let Err(error) = self.cleanup_all() {
            record_drop_cleanup_error(format!(
                "observation {} Drop temizliği başarısız: {error}",
                self.name.to_str().unwrap_or("?")
            ));
        }
    }
}

fn combine_create_abort(
    error: VerificationError,
    parent: &File,
    name: &CString,
) -> VerificationError {
    match abort_created_observation_dir(parent, name) {
        Ok(()) => error,
        Err(cleanup) => VerificationError::Io(format!("{error}; {cleanup}")),
    }
}

fn abort_created_observation_dir(parent: &File, name: &CString) -> Result<(), VerificationError> {
    let label = name.to_str().unwrap_or("");
    let opened = match open_child_private_dir_unverified_mode(parent, label) {
        Ok(dir) => dir,
        Err(_) => {
            let named = fstatat_nofollow(parent.as_raw_fd(), label);
            return match named {
                Err(VerificationError::Rejected(_)) => Ok(()),
                Ok(_) | Err(_) => Err(VerificationError::Io(
                    "yarım observation dizini temizlenemedi".into(),
                )),
            };
        }
    };
    let opened_stat = fstat_fd(&opened)?;
    let named = fstatat_nofollow(parent.as_raw_fd(), label)?;
    if named.st_dev != opened_stat.st_dev || named.st_ino != opened_stat.st_ino {
        return Err(VerificationError::Security(
            "yarım observation dizini değiştirildi; temizlik reddedildi".into(),
        ));
    }
    let rc = unsafe { libc::unlinkat(parent.as_raw_fd(), name.as_ptr(), libc::AT_REMOVEDIR) };
    if rc != 0 {
        let err = std::io::Error::last_os_error();
        if err.raw_os_error() == Some(libc::ENOENT) {
            return Ok(());
        }
        return Err(VerificationError::Io(
            "yarım observation dizini temizlenemedi".into(),
        ));
    }
    Ok(())
}

fn drop_cleanup_errors() -> &'static std::sync::Mutex<Vec<String>> {
    static ERRORS: std::sync::OnceLock<std::sync::Mutex<Vec<String>>> = std::sync::OnceLock::new();
    ERRORS.get_or_init(|| std::sync::Mutex::new(Vec::new()))
}

fn record_drop_cleanup_error(detail: String) {
    drop_cleanup_errors()
        .lock()
        .unwrap_or_else(|err| err.into_inner())
        .push(detail);
}

pub(crate) fn take_drop_cleanup_errors() -> Vec<String> {
    let mut guard = drop_cleanup_errors()
        .lock()
        .unwrap_or_else(|err| err.into_inner());
    std::mem::take(&mut *guard)
}

fn cleanup_named_regular_file(dir: &File, name: &str) -> Result<(), VerificationError> {
    let named = match fstatat_nofollow(dir.as_raw_fd(), name) {
        Ok(stat) => stat,
        Err(VerificationError::Rejected(_)) => return Ok(()),
        Err(error) => return Err(error),
    };
    if (named.st_mode & libc::S_IFMT) == libc::S_IFLNK {
        return Err(VerificationError::Security(
            "observation girdisi symlink; temizlik reddedildi".into(),
        ));
    }
    if (named.st_mode & libc::S_IFMT) != libc::S_IFREG {
        return Err(VerificationError::Security(
            "observation girdisi düzenli dosya değil; temizlik reddedildi".into(),
        ));
    }
    if named.st_uid != current_uid() {
        return Err(VerificationError::Security(
            "observation girdisi başka kullanıcıya ait; temizlik reddedildi".into(),
        ));
    }
    let name_c = c_name(name)?;
    let flags = libc::O_RDONLY | libc::O_CLOEXEC | libc::O_NOFOLLOW;
    let fd = unsafe { libc::openat(dir.as_raw_fd(), name_c.as_ptr(), flags) };
    if fd < 0 {
        let err = std::io::Error::last_os_error();
        if err.raw_os_error() == Some(libc::ENOENT) {
            return Ok(());
        }
        if err.raw_os_error() == Some(libc::ELOOP) {
            return Err(VerificationError::Security(
                "observation girdisi symlink; temizlik reddedildi".into(),
            ));
        }
        return Err(VerificationError::Io(
            "observation dosyası temizlik için açılamadı".into(),
        ));
    }
    let file = unsafe { File::from_raw_fd(fd) };
    let opened = file
        .metadata()
        .map_err(|_| VerificationError::Io("observation dosya kimliği okunamadı".into()))?;
    unlink_if_owned(dir, &name_c, opened.dev(), opened.ino())
}

fn write_exclusive_at(
    dir: &File,
    name: &str,
    bytes: &[u8],
) -> Result<ExclusiveFile, VerificationError> {
    let name_c = c_name(name)?;
    let flags = libc::O_RDWR | libc::O_CREAT | libc::O_EXCL | libc::O_CLOEXEC | libc::O_NOFOLLOW;
    let fd = unsafe {
        libc::openat(
            dir.as_raw_fd(),
            name_c.as_ptr(),
            flags,
            FILE_MODE as libc::c_uint,
        )
    };
    if fd < 0 {
        let err = std::io::Error::last_os_error();
        if err.raw_os_error() == Some(libc::EEXIST) || err.raw_os_error() == Some(libc::ELOOP) {
            return Err(VerificationError::Security(
                "hedef dosya zaten var veya symlink".into(),
            ));
        }
        return Err(VerificationError::Io("güvenli dosya oluşturulamadı".into()));
    }
    let mut file = unsafe { File::from_raw_fd(fd) };
    let dir_clone = dir
        .try_clone()
        .map_err(|_| VerificationError::Io("dizin descriptor kopyalanamadı".into()))?;
    let mut cleanup = OwnedCleanup {
        dir: dir_clone,
        name: name_c,
        dev: 0,
        ino: 0,
        armed: true,
    };
    let opened = match file.metadata() {
        Ok(meta) => meta,
        Err(_) => {
            cleanup.cleanup_now()?;
            return Err(VerificationError::Io("güvenli dosya doğrulanamadı".into()));
        }
    };
    cleanup.dev = opened.dev();
    cleanup.ino = opened.ino();
    if let Err(_err) = fchmod_file(&file, FILE_MODE)
        .and_then(|_| {
            file.write_all(bytes)
                .map_err(|_| VerificationError::Io("güvenli dosya yazılamadı".into()))
        })
        .and_then(|_| {
            file.sync_all()
                .map_err(|_| VerificationError::Io("güvenli dosya yazılamadı".into()))
        })
    {
        cleanup.cleanup_now().map_err(|cleanup_error| {
            VerificationError::Io(format!(
                "güvenli dosya yazılamadı; temizlik başarısız: {cleanup_error}"
            ))
        })?;
        return Err(VerificationError::Io("güvenli dosya yazılamadı".into()));
    }
    let opened = file
        .metadata()
        .map_err(|_| VerificationError::Io("güvenli dosya doğrulanamadı".into()))?;
    if !opened.is_file()
        || opened.nlink() != 1
        || opened.uid() != current_uid()
        || (opened.mode() & 0o777) != FILE_MODE
    {
        cleanup.cleanup_now().map_err(|cleanup_error| {
            VerificationError::Io(format!(
                "hedef düzenli tek bağlantılı dosya değil; temizlik başarısız: {cleanup_error}"
            ))
        })?;
        return Err(VerificationError::Security(
            "hedef düzenli tek bağlantılı dosya değil".into(),
        ));
    }
    Ok(ExclusiveFile { file, cleanup })
}

#[cfg(test)]
pub(crate) fn write_exclusive_private_file(
    path: &Path,
    bytes: &[u8],
) -> Result<ExclusiveFile, VerificationError> {
    let parent = path
        .parent()
        .ok_or_else(|| VerificationError::Security("dosya dizini yok".into()))?;
    let name = path
        .file_name()
        .and_then(|value| value.to_str())
        .ok_or_else(|| VerificationError::Security("dosya adı yok".into()))?;
    let dir = open_dir_nofollow(parent)?;
    write_exclusive_at(&dir, name, bytes)
}

pub(crate) struct OwnedCleanup {
    dir: File,
    name: CString,
    dev: u64,
    ino: u64,
    armed: bool,
}

impl OwnedCleanup {
    pub(crate) fn cleanup_now(&mut self) -> Result<(), VerificationError> {
        if !self.armed {
            return Ok(());
        }
        unlink_if_owned(&self.dir, &self.name, self.dev, self.ino)?;
        self.armed = false;
        Ok(())
    }

    pub(crate) fn disarm(&mut self) {
        self.armed = false;
    }
}

impl Drop for OwnedCleanup {
    fn drop(&mut self) {
        if let Err(error) = self.cleanup_now() {
            record_drop_cleanup_error(format!("dosya Drop temizliği başarısız: {error}"));
        }
    }
}

fn unlink_if_owned(
    dir: &File,
    name: &CString,
    dev: u64,
    ino: u64,
) -> Result<(), VerificationError> {
    let mut stat = unsafe { std::mem::zeroed::<libc::stat>() };
    let rc = unsafe {
        libc::fstatat(
            dir.as_raw_fd(),
            name.as_ptr(),
            &mut stat,
            libc::AT_SYMLINK_NOFOLLOW,
        )
    };
    if rc != 0 {
        let err = std::io::Error::last_os_error();
        if err.raw_os_error() == Some(libc::ENOENT) {
            return Ok(());
        }
        return Err(VerificationError::Io(
            "GUI dosya kimliği temizlik sırasında okunamadı".into(),
        ));
    }
    if (stat.st_mode & libc::S_IFMT) == libc::S_IFLNK {
        return Err(VerificationError::Security(
            "temizlik symlink girdiyi reddetti".into(),
        ));
    }
    if (stat.st_mode & libc::S_IFMT) != libc::S_IFREG {
        return Err(VerificationError::Security(
            "temizlik düzenli olmayan girdiyi reddetti".into(),
        ));
    }
    if stat.st_dev != dev || stat.st_ino != ino {
        return Ok(());
    }
    let unlinked = unsafe { libc::unlinkat(dir.as_raw_fd(), name.as_ptr(), 0) };
    if unlinked != 0 {
        let err = std::io::Error::last_os_error();
        if err.raw_os_error() == Some(libc::ENOENT) {
            return Ok(());
        }
        return Err(VerificationError::Io("GUI dosyası temizlenemedi".into()));
    }
    Ok(())
}

impl Drop for ExclusiveFile {
    fn drop(&mut self) {
        if let Err(error) = self.cleanup.cleanup_now() {
            record_drop_cleanup_error(format!("exclusive dosya Drop temizliği başarısız: {error}"));
        }
    }
}

pub(crate) struct ExclusiveFile {
    file: File,
    cleanup: OwnedCleanup,
}

impl ExclusiveFile {
    pub(crate) fn disarm(&mut self) {
        self.cleanup.disarm();
    }

    pub(crate) fn cleanup_now(&mut self) -> Result<(), VerificationError> {
        self.cleanup.cleanup_now()
    }

    pub(crate) fn file(&self) -> &File {
        &self.file
    }

    pub(crate) fn file_mut(&mut self) -> &mut File {
        &mut self.file
    }
}

pub(crate) fn validate_observation_id(observation_id: &str) -> Result<(), VerificationError> {
    let valid = observation_id.len() == 36
        && observation_id.starts_with("gui-")
        && observation_id[4..]
            .chars()
            .all(|ch| ch.is_ascii_hexdigit() && !ch.is_ascii_uppercase());
    if valid {
        Ok(())
    } else {
        Err(VerificationError::Security(
            "observation kimliği geçersiz".into(),
        ))
    }
}

pub(crate) fn validate_helper_capture_name(
    workspace_dir: &Path,
    observation_id: &str,
) -> Result<(), VerificationError> {
    validate_observation_id(observation_id)?;
    if workspace_dir.file_name().and_then(|name| name.to_str()) != Some(observation_id) {
        return Err(VerificationError::Security(
            "helper çalışma dizini observation kimliğiyle eşleşmiyor".into(),
        ));
    }
    let parent = open_verified_private_dir(
        workspace_dir
            .parent()
            .ok_or_else(|| VerificationError::Security("observation üst dizini yok".into()))?,
    )?;
    let workspace = open_child_private_dir(&parent, observation_id)?;
    let named = fstatat_nofollow(workspace.as_raw_fd(), GUI_CAPTURE_NAME)?;
    if (named.st_mode & libc::S_IFMT) != libc::S_IFREG {
        return Err(VerificationError::Security(
            "beklenen screenshot dosyası yok".into(),
        ));
    }
    Ok(())
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GuiWorkspaceScan {
    pub observation_id: String,
    pub has_screenshot: bool,
    pub has_transient_files: bool,
    pub unexpected: bool,
}

pub fn scan_gui_workspaces(root: &Path) -> Result<Vec<GuiWorkspaceScan>, VerificationError> {
    let gui_dir = root.join("evidence").join("gui");
    match fs::symlink_metadata(&gui_dir) {
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(_) => {
            return Err(VerificationError::Io("GUI kanıt dizini okunamadı".into()));
        }
        Ok(meta) if meta.file_type().is_symlink() || !meta.is_dir() => {
            return Err(VerificationError::Security(
                "GUI kanıt dizini symlink veya dizin değil".into(),
            ));
        }
        Ok(_) => {}
    }
    let mut scans = Vec::new();
    let entries = fs::read_dir(&gui_dir)
        .map_err(|_| VerificationError::Io("GUI kanıt dizini okunamadı".into()))?;
    for entry in entries {
        let entry =
            entry.map_err(|_| VerificationError::Io("GUI kanıt girdisi okunamadı".into()))?;
        let name = entry.file_name();
        let Some(observation_id) = name.to_str() else {
            scans.push(GuiWorkspaceScan {
                observation_id: entry.path().display().to_string(),
                has_screenshot: false,
                has_transient_files: false,
                unexpected: true,
            });
            continue;
        };
        if validate_observation_id(observation_id).is_err() {
            scans.push(GuiWorkspaceScan {
                observation_id: observation_id.to_string(),
                has_screenshot: false,
                has_transient_files: false,
                unexpected: true,
            });
            continue;
        }
        let workspace = entry.path();
        let workspace_meta = fs::symlink_metadata(&workspace)
            .map_err(|_| VerificationError::Io("observation girdisi okunamadı".into()))?;
        if workspace_meta.file_type().is_symlink() || !workspace_meta.is_dir() {
            scans.push(GuiWorkspaceScan {
                observation_id: observation_id.to_string(),
                has_screenshot: false,
                has_transient_files: false,
                unexpected: true,
            });
            continue;
        }
        scans.push(GuiWorkspaceScan {
            observation_id: observation_id.to_string(),
            has_screenshot: regular_file_nofollow(&workspace.join(GUI_SCREENSHOT_NAME))?,
            has_transient_files: regular_file_nofollow(&workspace.join(GUI_CAPTURE_NAME))?
                || regular_file_nofollow(&workspace.join(GUI_HELPER_NAME))?,
            unexpected: false,
        });
    }
    scans.sort_by(|left, right| left.observation_id.cmp(&right.observation_id));
    Ok(scans)
}

fn regular_file_nofollow(path: &Path) -> Result<bool, VerificationError> {
    match fs::symlink_metadata(path) {
        Ok(meta) => Ok(meta.is_file() && !meta.file_type().is_symlink()),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(_) => Err(VerificationError::Io(
            "observation dosya durumu okunamadı".into(),
        )),
    }
}

pub fn detect_gui_orphans(root: &Path) -> Result<Vec<String>, VerificationError> {
    let mut orphans = Vec::new();
    for scan in scan_gui_workspaces(root)? {
        if scan.unexpected || !scan.has_screenshot || scan.has_transient_files {
            orphans.push(scan.observation_id);
        }
    }
    orphans.sort();
    orphans.dedup();
    Ok(orphans)
}

fn keep_fd_inheritable(file: &File) -> Result<(), VerificationError> {
    let fd = file.as_raw_fd();
    let flags = unsafe { libc::fcntl(fd, libc::F_GETFD) };
    if flags < 0 {
        return Err(VerificationError::Io("helper fd okunamadı".into()));
    }
    if unsafe { libc::fcntl(fd, libc::F_SETFD, flags & !libc::FD_CLOEXEC) } < 0 {
        return Err(VerificationError::Io("helper fd hazırlanamadı".into()));
    }
    Ok(())
}

fn restore_fd_cloexec(file: &File) -> Result<(), VerificationError> {
    let fd = file.as_raw_fd();
    let flags = unsafe { libc::fcntl(fd, libc::F_GETFD) };
    if flags < 0 {
        return Err(VerificationError::Io("helper fd okunamadı".into()));
    }
    if unsafe { libc::fcntl(fd, libc::F_SETFD, flags | libc::FD_CLOEXEC) } < 0 {
        return Err(VerificationError::Io("helper fd kapatılamadı".into()));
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hash::sha256_hex;
    use std::os::fd::FromRawFd;
    use std::os::unix::fs::{symlink, PermissionsExt};
    use std::os::unix::net::UnixStream;

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "maraton-gui-write-{name}-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(&dir).unwrap();
        let mut permissions = fs::metadata(&dir).unwrap().permissions();
        permissions.set_mode(0o700);
        fs::set_permissions(&dir, permissions).unwrap();
        dir
    }

    fn file_hash(path: &Path) -> String {
        sha256_hex(&fs::read(path).unwrap())
    }

    fn gui_parent(name: &str) -> PathBuf {
        let root = temp_dir(name);
        let evidence = root.join("evidence");
        fs::create_dir(&evidence).unwrap();
        let mut permissions = fs::metadata(&evidence).unwrap().permissions();
        permissions.set_mode(0o700);
        fs::set_permissions(&evidence, permissions).unwrap();
        let gui = evidence.join("gui");
        fs::create_dir(&gui).unwrap();
        let mut permissions = fs::metadata(&gui).unwrap().permissions();
        permissions.set_mode(0o700);
        fs::set_permissions(&gui, permissions).unwrap();
        gui
    }

    #[test]
    fn helper_symlink_target_is_unchanged() {
        let dir = temp_dir("helper-symlink");
        let victim = dir.join("victim.py");
        fs::write(&victim, b"original-helper-bytes").unwrap();
        let before = file_hash(&victim);
        let helper = dir.join("observe_helper.py");
        symlink(&victim, &helper).unwrap();
        let err = match write_exclusive_private_file(&helper, b"forged-helper") {
            Ok(_) => panic!("symlink helper yazılmamalı"),
            Err(err) => err,
        };
        assert!(matches!(err, VerificationError::Security(_)));
        assert_eq!(file_hash(&victim), before);
        assert_eq!(fs::read(&victim).unwrap(), b"original-helper-bytes");
        assert!(fs::symlink_metadata(&helper)
            .unwrap()
            .file_type()
            .is_symlink());
    }

    #[test]
    fn existing_helper_file_is_not_overwritten() {
        let dir = temp_dir("helper-exists");
        let helper = dir.join("observe_helper.py");
        fs::write(&helper, b"already-present-helper").unwrap();
        let before = file_hash(&helper);
        let err = match write_exclusive_private_file(&helper, b"replacement-helper") {
            Ok(_) => panic!("var olan helper üzerine yazılmamalı"),
            Err(err) => err,
        };
        assert!(matches!(err, VerificationError::Security(_)));
        assert_eq!(file_hash(&helper), before);
        assert_eq!(fs::read(&helper).unwrap(), b"already-present-helper");
    }

    #[test]
    fn screenshot_symlink_target_is_unchanged() {
        let dir = temp_dir("shot-symlink");
        let victim = dir.join("victim.png");
        fs::write(&victim, b"original-screenshot-bytes").unwrap();
        let before = file_hash(&victim);
        let screenshot = dir.join("gui-observation.png");
        symlink(&victim, &screenshot).unwrap();
        let err = match write_exclusive_private_file(&screenshot, b"forged-png") {
            Ok(_) => panic!("symlink screenshot yazılmamalı"),
            Err(err) => err,
        };
        assert!(matches!(err, VerificationError::Security(_)));
        assert_eq!(file_hash(&victim), before);
        assert_eq!(fs::read(&victim).unwrap(), b"original-screenshot-bytes");
        assert!(fs::symlink_metadata(&screenshot)
            .unwrap()
            .file_type()
            .is_symlink());
    }

    #[test]
    fn existing_screenshot_file_is_not_overwritten() {
        let dir = temp_dir("shot-exists");
        let screenshot = dir.join("gui-observation.png");
        fs::write(&screenshot, b"already-present-png").unwrap();
        let before = file_hash(&screenshot);
        let err = match write_exclusive_private_file(&screenshot, b"replacement-png") {
            Ok(_) => panic!("var olan screenshot üzerine yazılmamalı"),
            Err(err) => err,
        };
        assert!(matches!(err, VerificationError::Security(_)));
        assert_eq!(file_hash(&screenshot), before);
        assert_eq!(fs::read(&screenshot).unwrap(), b"already-present-png");
    }

    #[test]
    fn exclusive_private_file_create_succeeds() {
        let dir = temp_dir("shot-ok");
        let path = dir.join("observe_helper_ok.py");
        let payload = b"print('ok')\n";
        let mut created = write_exclusive_private_file(&path, payload).unwrap();
        created.disarm();
        drop(created);
        assert_eq!(fs::read(&path).unwrap(), payload);
        assert_eq!(file_hash(&path), sha256_hex(payload));
        let mode = fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
    }

    #[test]
    fn helper_create_failure_on_unwritable_dir_creates_no_file() {
        let dir = temp_dir("helper-unwritable");
        let mut permissions = fs::metadata(&dir).unwrap().permissions();
        permissions.set_mode(0o555);
        fs::set_permissions(&dir, permissions).unwrap();
        let helper = dir.join("observe_helper_blocked.py");
        let err = match write_exclusive_private_file(&helper, b"blocked") {
            Ok(_) => panic!("yazılamayan dizinde dosya oluşmamalı"),
            Err(err) => err,
        };
        assert!(matches!(err, VerificationError::Io(_)));
        assert!(!helper.exists());
        let mut restore = fs::metadata(&dir).unwrap().permissions();
        restore.set_mode(0o700);
        fs::set_permissions(&dir, restore).unwrap();
    }

    #[test]
    fn helper_capture_path_must_match_observation_id() {
        let gui = gui_parent("capture-path");
        let observation_id = "gui-eeeeeeeeeeeeeeeeeeeeeeeeeeeeeeee";
        let mut workspace = ObservationWorkspace::create(&gui, observation_id).unwrap();
        let mut created = workspace
            .create_private_file(GUI_CAPTURE_NAME, b"png")
            .unwrap();
        created.disarm();
        validate_helper_capture_name(workspace.path(), observation_id).unwrap();
        let err =
            validate_helper_capture_name(workspace.path(), "gui-ffffffffffffffffffffffffffffffff")
                .unwrap_err();
        assert!(matches!(err, VerificationError::Security(_)));
        workspace.cleanup_all().unwrap();
    }

    #[test]
    fn owned_cleanup_does_not_delete_replaced_inode() {
        let dir = temp_dir("owned-replace");
        let path = dir.join("owned.bin");
        let mut created = write_exclusive_private_file(&path, b"owned-bytes").unwrap();
        fs::remove_file(&path).unwrap();
        fs::write(&path, b"replacement-bytes").unwrap();
        let before = file_hash(&path);
        created.cleanup_now().unwrap();
        assert!(path.is_file());
        assert_eq!(file_hash(&path), before);
        assert_eq!(fs::read(&path).unwrap(), b"replacement-bytes");
    }

    #[test]
    fn owned_cleanup_reports_unwritable_directory() {
        let dir = temp_dir("owned-unwritable");
        let path = dir.join("owned.bin");
        let mut created = write_exclusive_private_file(&path, b"owned-bytes").unwrap();
        let mut permissions = fs::metadata(&dir).unwrap().permissions();
        permissions.set_mode(0o555);
        fs::set_permissions(&dir, permissions).unwrap();
        let err = created.cleanup_now().unwrap_err();
        assert!(matches!(err, VerificationError::Io(_)));
        assert!(path.is_file());
        assert_eq!(fs::read(&path).unwrap(), b"owned-bytes");
        let mut restore = fs::metadata(&dir).unwrap().permissions();
        restore.set_mode(0o700);
        fs::set_permissions(&dir, restore).unwrap();
        created.cleanup_now().unwrap();
        assert!(!path.exists());
    }

    #[test]
    fn observation_workspace_is_exclusive_and_private() {
        let gui = gui_parent("workspace-excl");
        let observation_id = "gui-aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
        let mut workspace = ObservationWorkspace::create(&gui, observation_id).unwrap();
        let meta = fs::symlink_metadata(workspace.path()).unwrap();
        assert!(meta.is_dir());
        assert_eq!(meta.permissions().mode() & 0o777, 0o700);
        assert_eq!(meta.uid(), current_uid());
        let err = ObservationWorkspace::create(&gui, observation_id).unwrap_err();
        assert!(matches!(err, VerificationError::Security(_)));
        workspace.cleanup_all().unwrap();
        assert!(!workspace.path().exists());
        workspace.cleanup_all().unwrap();
    }

    #[test]
    fn preexisting_observation_directory_is_not_overwritten() {
        let gui = gui_parent("workspace-exists");
        let observation_id = "gui-bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
        let existing = gui.join(observation_id);
        fs::create_dir(&existing).unwrap();
        fs::write(existing.join("keep.txt"), b"preexisting-dir").unwrap();
        let before = file_hash(&existing.join("keep.txt"));
        let err = ObservationWorkspace::create(&gui, observation_id).unwrap_err();
        assert!(matches!(err, VerificationError::Security(_)));
        assert_eq!(file_hash(&existing.join("keep.txt")), before);
        assert_eq!(
            fs::read(existing.join("keep.txt")).unwrap(),
            b"preexisting-dir"
        );
    }

    #[test]
    fn symlink_observation_directory_is_rejected() {
        let gui = gui_parent("workspace-symlink");
        let observation_id = "gui-cccccccccccccccccccccccccccccccc";
        let victim = gui.join("victim-dir");
        fs::create_dir(&victim).unwrap();
        fs::write(victim.join("keep.txt"), b"symlink-target-dir").unwrap();
        let before = file_hash(&victim.join("keep.txt"));
        symlink(&victim, gui.join(observation_id)).unwrap();
        let err = ObservationWorkspace::create(&gui, observation_id).unwrap_err();
        assert!(matches!(err, VerificationError::Security(_)));
        assert!(fs::symlink_metadata(gui.join(observation_id))
            .unwrap()
            .file_type()
            .is_symlink());
        assert_eq!(file_hash(&victim.join("keep.txt")), before);
    }

    #[test]
    fn capture_file_mode_is_0600() {
        let gui = gui_parent("capture-mode");
        let observation_id = "gui-dddddddddddddddddddddddddddddddd";
        let mut workspace = ObservationWorkspace::create(&gui, observation_id).unwrap();
        let mut capture = workspace
            .create_private_file(GUI_CAPTURE_NAME, b"")
            .unwrap();
        let mode = fs::metadata(workspace.path().join(GUI_CAPTURE_NAME))
            .unwrap()
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(mode, 0o600);
        capture.cleanup_now().unwrap();
        workspace.cleanup_all().unwrap();
    }

    #[test]
    fn cleanup_refuses_replaced_symlink_directory() {
        let gui = gui_parent("workspace-replaced");
        let observation_id = "gui-ffffffffffffffffffffffffffffffff";
        let mut workspace = ObservationWorkspace::create(&gui, observation_id).unwrap();
        let path = workspace.path().to_path_buf();
        fs::remove_dir(&path).unwrap();
        let victim = gui.join("replaced-victim");
        fs::create_dir(&victim).unwrap();
        fs::write(victim.join("keep.txt"), b"do-not-touch").unwrap();
        symlink(&victim, &path).unwrap();
        let err = workspace.cleanup_all().unwrap_err();
        assert!(matches!(
            err,
            VerificationError::Security(_) | VerificationError::Io(_)
        ));
        assert_eq!(fs::read(victim.join("keep.txt")).unwrap(), b"do-not-touch");
        workspace.keep();
    }

    #[test]
    fn drop_cleanup_failure_is_recorded() {
        let _ = take_drop_cleanup_errors();
        let gui = gui_parent("drop-cleanup");
        let observation_id = "gui-abababababababababababababababab";
        let workspace = ObservationWorkspace::create(&gui, observation_id).unwrap();
        let path = workspace.path().to_path_buf();
        let mut permissions = fs::metadata(&path).unwrap().permissions();
        permissions.set_mode(0o555);
        fs::set_permissions(&path, permissions).unwrap();
        drop(workspace);
        let errors = take_drop_cleanup_errors();
        let mut restore = fs::metadata(&path).unwrap().permissions();
        restore.set_mode(0o700);
        fs::set_permissions(&path, restore).unwrap();
        let _ = fs::remove_dir_all(&path);
        assert!(
            errors
                .iter()
                .any(|item| item.contains("Drop temizliği başarısız")),
            "Drop temizlik hatası kaybolmamalı: {errors:?}"
        );
    }

    #[test]
    fn shared_dir_fstatat_unlinkat_can_delete_replaced_entry() {
        let dir = temp_dir("toctou-shared");
        let mut permissions = fs::metadata(&dir).unwrap().permissions();
        permissions.set_mode(0o755);
        fs::set_permissions(&dir, permissions).unwrap();
        let path = dir.join("shared.bin");
        fs::write(&path, b"owned").unwrap();
        let owned = fs::metadata(&path).unwrap();
        let dir_file = open_dir_nofollow(&dir).unwrap();
        let named = fstatat_nofollow(dir_file.as_raw_fd(), "shared.bin").unwrap();
        assert_eq!(named.st_ino, owned.ino());
        fs::remove_file(&path).unwrap();
        fs::write(&path, b"replacement").unwrap();
        let name = c_name("shared.bin").unwrap();
        let rc = unsafe { libc::unlinkat(dir_file.as_raw_fd(), name.as_ptr(), 0) };
        assert_eq!(rc, 0);
        assert!(
            !path.exists(),
            "paylaşılan dizinde fstatat sonrası unlinkat yarışı replacement dosyayı silebilir"
        );
    }

    const TINY_PNG: &[u8] = &[
        0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x48, 0x44,
        0x52, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1F,
        0x15, 0xC4, 0x89, 0x00, 0x00, 0x00, 0x0A, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9C, 0x63, 0x00,
        0x01, 0x00, 0x00, 0x05, 0x00, 0x01, 0x0D, 0x0A, 0x2D, 0xB4, 0x00, 0x00, 0x00, 0x00, 0x49,
        0x45, 0x4E, 0x44, 0xAE, 0x42, 0x60, 0x82,
    ];

    fn apply_required_memfd_seals(file: &File) {
        seal_capture_memfd(file).expect("test memfd mühürlenebilmeli");
    }

    #[test]
    fn memfd_png_read_accepts_anonymous_zero_nlink() {
        let mut capture = create_private_memfd("maraton-gui-capture-test", TINY_PNG).unwrap();
        let meta = capture.metadata().unwrap();
        assert_eq!(meta.nlink(), 0, "Linux memfd nlink değeri 0 olmalıdır");
        apply_required_memfd_seals(&capture);
        let bytes = read_png_from_owned_file(&mut capture)
            .expect("mühürlü anonim memfd capture nlink=0 olsa da okunmalı");
        assert_eq!(bytes, TINY_PNG);
    }

    #[test]
    fn unsealed_memfd_png_is_rejected() {
        let mut capture = create_private_memfd("maraton-gui-unsealed", TINY_PNG).unwrap();
        let err = read_png_from_owned_file(&mut capture).unwrap_err();
        assert!(
            matches!(err, VerificationError::Security(_)),
            "mühürsüz memfd reddedilmeli: {err}"
        );
    }

    #[test]
    fn memfd_with_incomplete_seals_is_rejected() {
        let capture = create_private_memfd("maraton-gui-partial-seal", TINY_PNG).unwrap();
        let rc = unsafe {
            libc::fcntl(
                capture.as_raw_fd(),
                libc::F_ADD_SEALS,
                libc::F_SEAL_GROW | libc::F_SEAL_SHRINK,
            )
        };
        assert_eq!(rc, 0, "kısmi seal uygulanabilmeli");
        let mut capture = capture;
        let err = read_png_from_owned_file(&mut capture).unwrap_err();
        assert!(
            matches!(err, VerificationError::Security(_)),
            "eksik seal kümesi reddedilmeli: {err}"
        );
    }

    #[test]
    fn sealed_memfd_cannot_be_rewritten() {
        let mut capture = create_private_memfd("maraton-gui-sealed-write", TINY_PNG).unwrap();
        apply_required_memfd_seals(&capture);
        let seals = unsafe { libc::fcntl(capture.as_raw_fd(), libc::F_GET_SEALS) };
        let required =
            libc::F_SEAL_WRITE | libc::F_SEAL_GROW | libc::F_SEAL_SHRINK | libc::F_SEAL_SEAL;
        assert_eq!(seals & required, required);
        capture.seek(SeekFrom::Start(0)).unwrap();
        assert!(
            capture.write_all(b"mutated").is_err(),
            "seal sonrası memfd içeriği değiştirilememeli"
        );
        let bytes = read_png_from_owned_file(&mut capture).unwrap();
        assert_eq!(bytes, TINY_PNG);
    }

    #[test]
    fn invalid_png_on_sealed_memfd_is_rejected() {
        let mut capture = create_private_memfd("maraton-gui-bad-png", b"not-a-png").unwrap();
        apply_required_memfd_seals(&capture);
        let err = read_png_from_owned_file(&mut capture).unwrap_err();
        assert!(matches!(err, VerificationError::Rejected(_)));
    }

    #[test]
    fn oversized_png_on_sealed_memfd_is_rejected() {
        let mut huge = TINY_PNG.to_vec();
        huge.resize(GUI_SCREENSHOT_BYTE_LIMIT + 1, 0);
        let mut capture = create_private_memfd("maraton-gui-huge-png", &huge).unwrap();
        apply_required_memfd_seals(&capture);
        let err = read_png_from_owned_file(&mut capture).unwrap_err();
        assert!(matches!(err, VerificationError::Rejected(_)));
    }

    #[test]
    fn closed_capture_descriptor_is_rejected() {
        let capture = create_private_memfd("maraton-gui-closed", TINY_PNG).unwrap();
        apply_required_memfd_seals(&capture);
        let fd = capture.as_raw_fd();
        drop(capture);
        let borrowed = unsafe { File::from_raw_fd(fd) };
        let mut borrowed = std::mem::ManuallyDrop::new(borrowed);
        let err = read_png_from_owned_file(&mut borrowed).unwrap_err();
        assert!(
            matches!(
                err,
                VerificationError::Io(_) | VerificationError::Security(_)
            ),
            "kapatılmış descriptor reddedilmeli: {err}"
        );
    }

    #[test]
    fn non_regular_descriptor_is_rejected() {
        let (reader, _writer) = UnixStream::pair().unwrap();
        let mut file = unsafe { File::from_raw_fd(reader.as_raw_fd()) };
        std::mem::forget(reader);
        let err = read_png_from_owned_file(&mut file).unwrap_err();
        assert!(matches!(err, VerificationError::Security(_)));
    }

    #[test]
    fn capture_with_wrong_mode_is_rejected() {
        let dir = temp_dir("wrong-mode");
        let path = dir.join("shot.png");
        fs::write(&path, TINY_PNG).unwrap();
        let mut permissions = fs::metadata(&path).unwrap().permissions();
        permissions.set_mode(0o644);
        fs::set_permissions(&path, permissions).unwrap();
        let mut file = File::open(&path).unwrap();
        let err = read_png_from_owned_file(&mut file).unwrap_err();
        assert!(matches!(err, VerificationError::Security(_)));
    }

    #[test]
    fn unlinked_regular_png_with_zero_nlink_is_rejected() {
        let dir = temp_dir("unlinked-nlink");
        let path = dir.join("gone.png");
        fs::write(&path, TINY_PNG).unwrap();
        let mut permissions = fs::metadata(&path).unwrap().permissions();
        permissions.set_mode(0o600);
        fs::set_permissions(&path, permissions).unwrap();
        let mut file = File::open(&path).unwrap();
        fs::remove_file(&path).unwrap();
        assert_eq!(file.metadata().unwrap().nlink(), 0);
        let err = read_png_from_owned_file(&mut file).unwrap_err();
        assert!(matches!(err, VerificationError::Security(_)));
    }
}
