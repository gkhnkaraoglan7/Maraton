//! GUI runtime configuration loaded in layers:
//! 1. Compiled defaults
//! 2. Tracked portable defaults from `config/maraton.toml` (override: `MARATON_APP_CONFIG`)
//! 3. Host-specific runtime config from `${XDG_CONFIG_HOME:-$HOME/.config}/maraton/gui-runtime.toml`
//!    (override: `MARATON_GUI_RUNTIME_CONFIG`)
//! 4. Explicit environment variable overrides (`MARATON_GUI_COLLECTOR_*`, `MARATON_GUI_PORTAL_BROKER_*`)
//!
//! Collector and broker UIDs are never guessed from account names. Missing UIDs
//! leave production GUI observation fail-closed.

use crate::collector_ipc::{
    DEFAULT_GUI_COLLECTOR_SOCKET, GUI_COLLECTOR_SOCKET_ENV, GUI_COLLECTOR_UID_ENV,
};
use crate::error::VerificationError;
use crate::gui::GUI_SCREENSHOT_BYTE_LIMIT;
use crate::portal_broker::{
    default_portal_broker_socket, GUI_PORTAL_BROKER_SOCKET_ENV, GUI_PORTAL_BROKER_UID_ENV,
};
use std::fs::{self, File};
use std::io::Read;
use std::os::fd::FromRawFd;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::time::Duration;

pub const GUI_OBSERVATION_TIMEOUT_MS_DEFAULT: u64 = 20_000;
pub const MARATON_APP_CONFIG_ENV: &str = "MARATON_APP_CONFIG";
pub const MARATON_GUI_RUNTIME_CONFIG_ENV: &str = "MARATON_GUI_RUNTIME_CONFIG";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GuiRuntimeConfig {
    pub collector_socket: Option<PathBuf>,
    pub collector_uid: Option<u32>,
    pub broker_socket: Option<PathBuf>,
    pub broker_uid: Option<u32>,
    pub observation_timeout_ms: u64,
    pub screenshot_byte_limit: usize,
}

impl GuiRuntimeConfig {
    pub fn observation_timeout(&self) -> Duration {
        Duration::from_millis(self.observation_timeout_ms.max(1))
    }
}

pub fn default_app_config_path() -> PathBuf {
    if let Some(raw) = std::env::var_os(MARATON_APP_CONFIG_ENV) {
        if !raw.is_empty() {
            return PathBuf::from(raw);
        }
    }
    project_root().join("config").join("maraton.toml")
}

pub fn default_gui_runtime_config_path() -> Option<PathBuf> {
    if let Some(raw) = std::env::var_os(MARATON_GUI_RUNTIME_CONFIG_ENV) {
        if !raw.is_empty() {
            return Some(PathBuf::from(raw));
        }
    }
    if let Some(xdg) = std::env::var_os("XDG_CONFIG_HOME") {
        if !xdg.is_empty() {
            return Some(PathBuf::from(xdg).join("maraton").join("gui-runtime.toml"));
        }
    }
    std::env::var_os("HOME")
        .filter(|v| !v.is_empty())
        .map(|home| {
            PathBuf::from(home)
                .join(".config")
                .join("maraton")
                .join("gui-runtime.toml")
        })
}

fn project_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../..")
        .canonicalize()
        .unwrap_or_else(|_| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../.."))
}

/// Load GUI runtime configuration from `app_path` (portable defaults).
///
/// When `app_path` is `None`, also layers the host-specific `gui-runtime.toml`
/// (if present). Callers that need explicit control over both layers (such as
/// production engine startup) should call `load_gui_runtime_config_layers`.
pub fn load_gui_runtime_config(
    app_path: Option<&Path>,
) -> Result<GuiRuntimeConfig, VerificationError> {
    if app_path.is_some() {
        load_gui_runtime_config_layers(app_path, None)
    } else {
        let runtime_path = default_gui_runtime_config_path();
        load_gui_runtime_config_layers(None, runtime_path.as_deref())
    }
}

/// Load GUI runtime configuration using the documented precedence:
/// compiled defaults < tracked `app_path` < host-specific `runtime_path` < env overrides.
pub fn load_gui_runtime_config_layers(
    app_path: Option<&Path>,
    runtime_path: Option<&Path>,
) -> Result<GuiRuntimeConfig, VerificationError> {
    let base_path = app_path
        .map(Path::to_path_buf)
        .unwrap_or_else(default_app_config_path);
    let base_text = fs::read_to_string(&base_path)
        .map_err(|_| VerificationError::Invalid("GUI yapılandırması okunamadı".into()))?;
    let base_parsed: toml::Value = toml::from_str(&base_text)
        .map_err(|_| VerificationError::Invalid("GUI yapılandırması okunamadı".into()))?;

    let mut collector_socket = Some(PathBuf::from(DEFAULT_GUI_COLLECTOR_SOCKET));
    let mut collector_uid = None;
    let mut broker_socket = default_portal_broker_socket();
    let mut broker_uid = None;
    let mut observation_timeout_ms = GUI_OBSERVATION_TIMEOUT_MS_DEFAULT;
    let mut screenshot_byte_limit = GUI_SCREENSHOT_BYTE_LIMIT;

    apply_gui_table(
        base_parsed.get("gui"),
        &mut collector_socket,
        &mut collector_uid,
        &mut broker_socket,
        &mut broker_uid,
        &mut observation_timeout_ms,
        &mut screenshot_byte_limit,
    )?;

    let explicit_runtime_override = std::env::var_os(MARATON_GUI_RUNTIME_CONFIG_ENV)
        .filter(|v| !v.is_empty())
        .map(PathBuf::from);
    if let Some(rt_path) = runtime_path {
        let is_explicit = explicit_runtime_override
            .as_deref()
            .is_some_and(|override_path| override_path == rt_path);
        if let Some(rt_text) = read_private_runtime_config(rt_path, is_explicit)? {
            let rt_parsed: toml::Value = toml::from_str(&rt_text).map_err(|_| {
                VerificationError::Invalid("Makineye özel GUI yapılandırması bozuk".into())
            })?;
            apply_gui_table(
                rt_parsed.get("gui"),
                &mut collector_socket,
                &mut collector_uid,
                &mut broker_socket,
                &mut broker_uid,
                &mut observation_timeout_ms,
                &mut screenshot_byte_limit,
            )?;
        }
    }

    if observation_timeout_ms == 0 {
        return Err(VerificationError::Invalid(
            "gui.observation_timeout_ms geçersiz".into(),
        ));
    }
    if screenshot_byte_limit == 0 || screenshot_byte_limit > GUI_SCREENSHOT_BYTE_LIMIT {
        return Err(VerificationError::Invalid(
            "gui.screenshot_byte_limit geçersiz".into(),
        ));
    }

    if let Some(raw) = std::env::var_os(GUI_COLLECTOR_SOCKET_ENV) {
        collector_socket = if raw.is_empty() {
            None
        } else {
            Some(PathBuf::from(raw))
        };
    }
    if let Ok(raw) = std::env::var(GUI_COLLECTOR_UID_ENV) {
        collector_uid = parse_uid_override(&raw, GUI_COLLECTOR_UID_ENV)?;
    }
    if let Some(raw) = std::env::var_os(GUI_PORTAL_BROKER_SOCKET_ENV) {
        broker_socket = if raw.is_empty() {
            None
        } else {
            Some(PathBuf::from(raw))
        };
    }
    if let Ok(raw) = std::env::var(GUI_PORTAL_BROKER_UID_ENV) {
        broker_uid = parse_uid_override(&raw, GUI_PORTAL_BROKER_UID_ENV)?;
    }

    Ok(GuiRuntimeConfig {
        collector_socket,
        collector_uid,
        broker_socket,
        broker_uid,
        observation_timeout_ms,
        screenshot_byte_limit,
    })
}

fn read_private_runtime_config(
    path: &Path,
    required: bool,
) -> Result<Option<String>, VerificationError> {
    let c_path = std::ffi::CString::new(path.as_os_str().as_bytes())
        .map_err(|_| VerificationError::Security("GUI runtime config yolu geçersiz".into()))?;
    let flags = libc::O_RDONLY | libc::O_CLOEXEC | libc::O_NOFOLLOW;
    let fd = unsafe { libc::open(c_path.as_ptr(), flags) };
    if fd < 0 {
        let err = std::io::Error::last_os_error();
        if err.raw_os_error() == Some(libc::ENOENT) && !required {
            return Ok(None);
        }
        if err.raw_os_error() == Some(libc::ELOOP) {
            return Err(VerificationError::Security(
                "GUI runtime config symlink olamaz".into(),
            ));
        }
        return Err(VerificationError::Invalid(
            "Makineye özel GUI yapılandırması okunamadı".into(),
        ));
    }
    let mut file = unsafe { File::from_raw_fd(fd) };
    let meta = file
        .metadata()
        .map_err(|_| VerificationError::Invalid("GUI runtime config doğrulanamadı".into()))?;
    let my_uid = unsafe { libc::geteuid() };
    if !meta.is_file() || meta.nlink() != 1 {
        return Err(VerificationError::Security(
            "GUI runtime config düzenli tek bağlantılı dosya olmalıdır".into(),
        ));
    }
    if meta.uid() != my_uid {
        return Err(VerificationError::Security(
            "GUI runtime config mevcut kullanıcıya ait olmalıdır".into(),
        ));
    }
    if (meta.mode() & 0o077) != 0 {
        return Err(VerificationError::Security(
            "GUI runtime config izni 0600 olmalıdır".into(),
        ));
    }
    let mut text = String::new();
    file.read_to_string(&mut text)
        .map_err(|_| VerificationError::Invalid("GUI runtime config okunamadı".into()))?;
    Ok(Some(text))
}

#[allow(clippy::too_many_arguments)]
fn apply_gui_table(
    gui: Option<&toml::Value>,
    collector_socket: &mut Option<PathBuf>,
    collector_uid: &mut Option<u32>,
    broker_socket: &mut Option<PathBuf>,
    broker_uid: &mut Option<u32>,
    observation_timeout_ms: &mut u64,
    screenshot_byte_limit: &mut usize,
) -> Result<(), VerificationError> {
    if let Some(value) = optional_path(gui, "collector_socket")? {
        *collector_socket = Some(value);
    }
    if let Some(value) = optional_uid(gui, "collector_uid")? {
        *collector_uid = Some(value);
    }
    if let Some(value) = optional_path(gui, "broker_socket")? {
        *broker_socket = Some(value);
    }
    if let Some(value) = optional_uid(gui, "broker_uid")? {
        *broker_uid = Some(value);
    }
    if let Some(value) = optional_u64(gui, "observation_timeout_ms")? {
        *observation_timeout_ms = value;
    }
    if let Some(value) = optional_usize(gui, "screenshot_byte_limit")? {
        *screenshot_byte_limit = value;
    }
    Ok(())
}

fn optional_path(
    gui: Option<&toml::Value>,
    key: &str,
) -> Result<Option<PathBuf>, VerificationError> {
    let Some(table) = gui else {
        return Ok(None);
    };
    let Some(value) = table.get(key) else {
        return Ok(None);
    };
    let raw = value
        .as_str()
        .ok_or_else(|| VerificationError::Invalid(format!("gui.{key} metin olmalıdır")))?;
    if raw.trim().is_empty() {
        return Ok(None);
    }
    Ok(Some(PathBuf::from(raw)))
}

fn optional_uid(gui: Option<&toml::Value>, key: &str) -> Result<Option<u32>, VerificationError> {
    let Some(table) = gui else {
        return Ok(None);
    };
    let Some(value) = table.get(key) else {
        return Ok(None);
    };
    if let Some(number) = value.as_integer() {
        if number < 0 || number > i64::from(u32::MAX) {
            return Err(VerificationError::Invalid(format!("gui.{key} geçersiz")));
        }
        return Ok(Some(number as u32));
    }
    if let Some(raw) = value.as_str() {
        return parse_uid_override(raw, &format!("gui.{key}"));
    }
    Err(VerificationError::Invalid(format!(
        "gui.{key} UID olmalıdır"
    )))
}

fn optional_u64(gui: Option<&toml::Value>, key: &str) -> Result<Option<u64>, VerificationError> {
    let Some(table) = gui else {
        return Ok(None);
    };
    let Some(value) = table.get(key) else {
        return Ok(None);
    };
    let number = value
        .as_integer()
        .ok_or_else(|| VerificationError::Invalid(format!("gui.{key} tamsayı olmalıdır")))?;
    if number < 0 {
        return Err(VerificationError::Invalid(format!("gui.{key} geçersiz")));
    }
    Ok(Some(number as u64))
}

fn optional_usize(
    gui: Option<&toml::Value>,
    key: &str,
) -> Result<Option<usize>, VerificationError> {
    Ok(optional_u64(gui, key)?.map(|value| value as usize))
}

fn parse_uid_override(raw: &str, label: &str) -> Result<Option<u32>, VerificationError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    let parsed = trimmed
        .parse::<u32>()
        .map_err(|_| VerificationError::Security(format!("{label} geçersiz")))?;
    Ok(Some(parsed))
}
