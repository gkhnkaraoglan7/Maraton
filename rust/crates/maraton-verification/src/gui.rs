use crate::error::VerificationError;
use crate::hash::sha256_hex;
use chrono::{SecondsFormat, Utc};
use serde::{Deserialize, Serialize};
use std::ffi::CString;
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::os::fd::{AsRawFd, FromRawFd};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};
use uuid::Uuid;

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
    screenshot_dir: &Path,
    observation_id: &str,
) -> Result<GuiObservation, VerificationError> {
    validate_observation_id(observation_id)?;
    fs::create_dir_all(screenshot_dir)
        .map_err(|_| VerificationError::Io("GUI gözlem dizini hazırlanamadı".into()))?;
    let capture_path = expected_capture_path(screenshot_dir, observation_id);
    let mut capture = write_exclusive_private_file(&capture_path, b"")?;
    match observe_via_owned_capture(screenshot_dir, observation_id, &capture_path, &mut capture) {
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
    screenshot_dir: &Path,
    observation_id: &str,
    capture_path: &Path,
    capture: &mut ExclusiveFile,
) -> Result<GuiObservation, VerificationError> {
    let helper = screenshot_dir.join(format!("observe_helper_{}.py", Uuid::new_v4().simple()));
    let helper_owned = write_exclusive_private_file(&helper, HELPER_SOURCE.as_bytes())?;
    let mut helper_guard = HelperFileGuard {
        helper: helper_owned,
    };
    keep_fd_inheritable(&helper_guard.helper.file)?;
    keep_fd_inheritable(capture.file())?;
    let helper_fd = helper_guard.helper.file.as_raw_fd();
    let capture_fd = capture.file().as_raw_fd();
    let mut child = Command::new(PYTHON)
        .arg(format!("/proc/self/fd/{helper_fd}"))
        .arg(screenshot_dir)
        .arg(observation_id)
        .arg(format!("/proc/self/fd/{capture_fd}"))
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|_| VerificationError::Io("GUI gözlem yardımcısı başlatılamadı".into()))?;
    if restore_fd_cloexec(&helper_guard.helper.file).is_err()
        || restore_fd_cloexec(capture.file()).is_err()
    {
        let _ = child.kill();
        let _ = child.wait();
        helper_guard.cleanup_now()?;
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
                helper_guard.cleanup_now()?;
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
                helper_guard.cleanup_now()?;
                return Err(VerificationError::Io(
                    "GUI gözlem yardımcısı beklenemedi".into(),
                ));
            }
        }
    };
    let stdout = stdout_reader.join().unwrap_or_default();
    let _stderr = stderr_reader.join().unwrap_or_default();
    helper_guard.cleanup_now()?;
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
    let screenshot_path = match parsed.screenshot_path.as_deref() {
        Some(path) => PathBuf::from(path),
        None => {
            return Err(VerificationError::Security(
                "helper screenshot yolu yok".into(),
            ));
        }
    };
    validate_helper_capture_path(screenshot_dir, observation_id, &screenshot_path)?;
    validate_owned_capture_identity(capture_path, capture.file())?;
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

#[derive(Debug, Deserialize)]
struct HelperOutput {
    ok: bool,
    error: Option<String>,
    focused_window: Option<String>,
    windows: Option<Vec<String>>,
    ui_elements: Option<Vec<String>>,
    screenshot_path: Option<String>,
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

fn read_png_from_owned_file(file: &mut File) -> Result<Vec<u8>, VerificationError> {
    let opened = file
        .metadata()
        .map_err(|_| VerificationError::Io("GUI capture doğrulanamadı".into()))?;
    if !opened.is_file() || opened.nlink() != 1 {
        return Err(VerificationError::Security(
            "GUI capture düzenli tek bağlantılı dosya değil".into(),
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
    capture_path: &Path,
    file: &File,
) -> Result<(), VerificationError> {
    let path_meta = fs::symlink_metadata(capture_path)
        .map_err(|_| VerificationError::Security("beklenen screenshot dosyası yok".into()))?;
    if path_meta.file_type().is_symlink() {
        return Err(VerificationError::Security(
            "capture symlink reddedildi".into(),
        ));
    }
    let opened = file
        .metadata()
        .map_err(|_| VerificationError::Io("GUI capture doğrulanamadı".into()))?;
    if path_meta.dev() != opened.dev() || path_meta.ino() != opened.ino() {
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

fn libc_o_nofollow() -> i32 {
    libc::O_NOFOLLOW
}

fn libc_e_loop() -> i32 {
    libc::ELOOP
}

fn read_pipe(pipe: Option<impl Read>) -> Vec<u8> {
    let mut bytes = Vec::new();
    if let Some(mut pipe) = pipe {
        let _ = pipe.read_to_end(&mut bytes);
    }
    bytes
}

struct HelperFileGuard {
    helper: ExclusiveFile,
}

impl HelperFileGuard {
    fn cleanup_now(&mut self) -> Result<(), VerificationError> {
        self.helper.cleanup_now()
    }
}

impl Drop for HelperFileGuard {
    fn drop(&mut self) {
        let _ = self.helper.cleanup_now();
    }
}

#[derive(Clone, Debug)]
pub(crate) struct OwnedPath {
    dir: PathBuf,
    name: CString,
    dev: u64,
    ino: u64,
}

impl OwnedPath {
    fn from_file(path: &Path, file: &File) -> Result<Self, VerificationError> {
        let meta = file
            .metadata()
            .map_err(|_| VerificationError::Io("güvenli dosya doğrulanamadı".into()))?;
        Self::from_identity(path, meta.dev(), meta.ino())
    }

    fn from_identity(path: &Path, dev: u64, ino: u64) -> Result<Self, VerificationError> {
        let dir = path
            .parent()
            .ok_or_else(|| VerificationError::Security("dosya dizini yok".into()))?
            .to_path_buf();
        let name = path
            .file_name()
            .ok_or_else(|| VerificationError::Security("dosya adı yok".into()))?;
        let name = CString::new(name.as_bytes())
            .map_err(|_| VerificationError::Security("dosya adı geçersiz".into()))?;
        Ok(Self {
            dir,
            name,
            dev,
            ino,
        })
    }

    pub(crate) fn unlink_if_owned(&self) -> Result<(), VerificationError> {
        let dir_flags = libc::O_RDONLY | libc::O_DIRECTORY | libc::O_CLOEXEC | libc::O_NOFOLLOW;
        let dir_c = CString::new(self.dir.as_os_str().as_bytes())
            .map_err(|_| VerificationError::Security("dosya dizini geçersiz".into()))?;
        // SAFETY: dir_c is a valid C path for the owned parent directory.
        let dir_fd = unsafe { libc::open(dir_c.as_ptr(), dir_flags) };
        if dir_fd < 0 {
            return Err(VerificationError::Io(
                "GUI dosya dizini temizlik için açılamadı".into(),
            ));
        }
        let dir_file = unsafe { File::from_raw_fd(dir_fd) };
        let mut stat = unsafe { std::mem::zeroed::<libc::stat>() };
        // SAFETY: dir_file is an open directory fd; name is a CString file name;
        // AT_SYMLINK_NOFOLLOW keeps the check on the directory entry itself.
        let rc = unsafe {
            libc::fstatat(
                dir_file.as_raw_fd(),
                self.name.as_ptr(),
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
        if (stat.st_mode & libc::S_IFMT) != libc::S_IFREG {
            return Ok(());
        }
        if stat.st_dev as u64 != self.dev || stat.st_ino as u64 != self.ino {
            return Ok(());
        }
        // SAFETY: unlinkat uses the same dirfd and name after inode match.
        let unlinked = unsafe { libc::unlinkat(dir_file.as_raw_fd(), self.name.as_ptr(), 0) };
        if unlinked != 0 {
            let err = std::io::Error::last_os_error();
            if err.raw_os_error() == Some(libc::ENOENT) {
                return Ok(());
            }
            return Err(VerificationError::Io("GUI dosyası temizlenemedi".into()));
        }
        Ok(())
    }
}

pub(crate) struct OwnedCleanup {
    owned: Option<OwnedPath>,
}

impl OwnedCleanup {
    pub(crate) fn from_created(path: &Path, file: &File) -> Result<Self, VerificationError> {
        Ok(Self {
            owned: Some(OwnedPath::from_file(path, file)?),
        })
    }

    pub(crate) fn cleanup_now(&mut self) -> Result<(), VerificationError> {
        if let Some(owned) = self.owned.take() {
            if let Err(error) = owned.unlink_if_owned() {
                self.owned = Some(owned);
                return Err(error);
            }
        }
        Ok(())
    }

    pub(crate) fn disarm(&mut self) {
        self.owned = None;
    }
}

impl Drop for OwnedCleanup {
    fn drop(&mut self) {
        let _ = self.cleanup_now();
    }
}

impl Drop for ExclusiveFile {
    fn drop(&mut self) {
        let _ = self.cleanup.cleanup_now();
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

pub(crate) fn expected_capture_path(screenshot_dir: &Path, observation_id: &str) -> PathBuf {
    screenshot_dir.join(format!("{observation_id}.capture.png"))
}

pub(crate) fn validate_helper_capture_path(
    screenshot_dir: &Path,
    observation_id: &str,
    reported: &Path,
) -> Result<(), VerificationError> {
    validate_observation_id(observation_id)?;
    let expected = expected_capture_path(screenshot_dir, observation_id);
    let reported_name = reported.file_name().and_then(|name| name.to_str());
    let expected_name = expected.file_name().and_then(|name| name.to_str());
    if reported_name != expected_name {
        return Err(VerificationError::Security(
            "helper screenshot yolu observation kimliğiyle eşleşmiyor".into(),
        ));
    }
    let scope = screenshot_dir
        .canonicalize()
        .map_err(|_| VerificationError::Io("GUI gözlem dizini doğrulanamadı".into()))?;
    let reported_canon = reported
        .canonicalize()
        .map_err(|_| VerificationError::Security("helper screenshot yolu geçersiz".into()))?;
    let expected_canon = expected
        .canonicalize()
        .map_err(|_| VerificationError::Security("beklenen screenshot dosyası yok".into()))?;
    if reported_canon != expected_canon || !reported_canon.starts_with(&scope) {
        return Err(VerificationError::Security(
            "helper screenshot yolu collector dizini dışında".into(),
        ));
    }
    Ok(())
}

pub(crate) fn write_exclusive_private_file(
    path: &Path,
    bytes: &[u8],
) -> Result<ExclusiveFile, VerificationError> {
    let mut file = OpenOptions::new()
        .read(true)
        .write(true)
        .create_new(true)
        .mode(0o600)
        .custom_flags(libc_o_nofollow())
        .open(path)
        .map_err(|err| {
            if err.raw_os_error() == Some(libc::EEXIST) || err.raw_os_error() == Some(libc::ELOOP) {
                VerificationError::Security("hedef dosya zaten var veya symlink".into())
            } else {
                VerificationError::Io("güvenli dosya oluşturulamadı".into())
            }
        })?;
    let mut cleanup = OwnedCleanup::from_created(path, &file)?;
    if let Err(_err) = force_private_mode(&file)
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
    if !opened.is_file() || opened.nlink() != 1 {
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

fn force_private_mode(file: &File) -> Result<(), VerificationError> {
    use std::os::unix::fs::PermissionsExt;
    let mut permissions = file
        .metadata()
        .map_err(|_| VerificationError::Io("güvenli dosya doğrulanamadı".into()))?
        .permissions();
    permissions.set_mode(0o600);
    file.set_permissions(permissions)
        .map_err(|_| VerificationError::Io("güvenli dosya izni ayarlanamadı".into()))
}

fn keep_fd_inheritable(file: &File) -> Result<(), VerificationError> {
    let fd = file.as_raw_fd();
    // SAFETY: fd is an open File owned by this process; F_GETFD/F_SETFD do not
    // close the descriptor and only adjust close-on-exec.
    let flags = unsafe { libc::fcntl(fd, libc::F_GETFD) };
    if flags < 0 {
        return Err(VerificationError::Io("helper fd okunamadı".into()));
    }
    // SAFETY: same open File; clearing FD_CLOEXEC is required so the child can
    // execute /proc/self/fd/N without reopening the helper path.
    if unsafe { libc::fcntl(fd, libc::F_SETFD, flags & !libc::FD_CLOEXEC) } < 0 {
        return Err(VerificationError::Io("helper fd hazırlanamadı".into()));
    }
    Ok(())
}

fn restore_fd_cloexec(file: &File) -> Result<(), VerificationError> {
    let fd = file.as_raw_fd();
    // SAFETY: fd is an open File owned by this process.
    let flags = unsafe { libc::fcntl(fd, libc::F_GETFD) };
    if flags < 0 {
        return Err(VerificationError::Io("helper fd okunamadı".into()));
    }
    // SAFETY: restore FD_CLOEXEC after the child inherited the descriptor.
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
    use std::os::unix::fs::{symlink, PermissionsExt};

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "maraton-gui-write-{name}-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn file_hash(path: &Path) -> String {
        sha256_hex(&fs::read(path).unwrap())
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
        let dir = temp_dir("capture-path");
        let observation_id = "gui-eeeeeeeeeeeeeeeeeeeeeeeeeeeeeeee";
        let expected = expected_capture_path(&dir, observation_id);
        fs::write(&expected, b"png").unwrap();
        validate_helper_capture_path(&dir, observation_id, &expected).unwrap();
        let other = dir.join("gui-ffffffffffffffffffffffffffffffff.capture.png");
        fs::write(&other, b"other").unwrap();
        let err = validate_helper_capture_path(&dir, observation_id, &other).unwrap_err();
        assert!(matches!(err, VerificationError::Security(_)));
        assert_eq!(file_hash(&other), sha256_hex(b"other"));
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
}
