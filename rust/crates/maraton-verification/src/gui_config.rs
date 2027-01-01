//! Central GUI runtime configuration loaded from `config/maraton.toml`.
//!
//! Environment variables are documented overrides only. Collector and broker
//! UIDs are never guessed from account names.

use crate::collector_ipc::{
    DEFAULT_GUI_COLLECTOR_SOCKET, GUI_COLLECTOR_SOCKET_ENV, GUI_COLLECTOR_UID_ENV,
};
use crate::error::VerificationError;
use crate::gui::GUI_SCREENSHOT_BYTE_LIMIT;
use crate::portal_broker::{
    default_portal_broker_socket, GUI_PORTAL_BROKER_SOCKET_ENV, GUI_PORTAL_BROKER_UID_ENV,
};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

pub const GUI_OBSERVATION_TIMEOUT_MS_DEFAULT: u64 = 20_000;
pub const MARATON_APP_CONFIG_ENV: &str = "MARATON_APP_CONFIG";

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

fn project_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../..")
        .canonicalize()
        .unwrap_or_else(|_| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../.."))
}

pub fn load_gui_runtime_config(
    app_path: Option<&Path>,
) -> Result<GuiRuntimeConfig, VerificationError> {
    let path = app_path
        .map(Path::to_path_buf)
        .unwrap_or_else(default_app_config_path);
    let text = fs::read_to_string(&path)
        .map_err(|_| VerificationError::Invalid("GUI yapılandırması okunamadı".into()))?;
    let parsed: toml::Value = toml::from_str(&text)
        .map_err(|_| VerificationError::Invalid("GUI yapılandırması okunamadı".into()))?;
    let gui = parsed.get("gui");

    let mut collector_socket = optional_path(gui, "collector_socket")?
        .or_else(|| Some(PathBuf::from(DEFAULT_GUI_COLLECTOR_SOCKET)));
    let mut collector_uid = optional_uid(gui, "collector_uid")?;
    let mut broker_socket = optional_path(gui, "broker_socket")?;
    if broker_socket.is_none() {
        broker_socket = default_portal_broker_socket();
    }
    let mut broker_uid = optional_uid(gui, "broker_uid")?;
    let observation_timeout_ms =
        optional_u64(gui, "observation_timeout_ms")?.unwrap_or(GUI_OBSERVATION_TIMEOUT_MS_DEFAULT);
    if observation_timeout_ms == 0 {
        return Err(VerificationError::Invalid(
            "gui.observation_timeout_ms geçersiz".into(),
        ));
    }
    let screenshot_byte_limit =
        optional_usize(gui, "screenshot_byte_limit")?.unwrap_or(GUI_SCREENSHOT_BYTE_LIMIT);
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
