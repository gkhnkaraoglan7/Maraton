//! Session-UID Portal Broker (`maraton-gui-portal-broker`) and Unix socket IPC client.
//!
//! Security boundary:
//! - Runs inside the user's GNOME/Wayland session UID so it has access to
//!   `WAYLAND_DISPLAY`, `DBUS_SESSION_BUS_ADDRESS`, AT-SPI, and `xdg-desktop-portal`.
//! - Never accesses collector storage (`/var/lib/maraton-gui-collector`).
//! - Executes the read-only Python helper (`gui_observe.py`) and captures PNG bytes
//!   using anonymous `memfd` descriptors (`0600`), creating no observation files on disk.
//! - Authenticates IPC callers with `SO_PEERCRED` against an explicit UID allowlist.

use crate::collector_ipc::{linger_rejected_ipc_connection, peer_credentials};
use crate::error::VerificationError;
use crate::gui::{
    gui_session_available, observe_via_memfd, session_id_hash, validate_observation,
    validate_observation_id, validate_png_bytes, GuiObservation, GUI_SCREENSHOT_BYTE_LIMIT,
};
use crate::hash::sha256_hex;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::fs;
use std::io::{Read, Write};
use std::os::unix::fs::{FileTypeExt, MetadataExt, PermissionsExt};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::time::Duration;

pub const GUI_PORTAL_BROKER_PROTOCOL_VERSION: u32 = 1;
pub const GUI_PORTAL_BROKER_SOCKET_ENV: &str = "MARATON_GUI_PORTAL_BROKER_SOCKET";
pub const GUI_PORTAL_BROKER_UID_ENV: &str = "MARATON_GUI_PORTAL_BROKER_UID";
const MAX_HEADER_BYTES: usize = 64 * 1024;
const IPC_TIMEOUT: Duration = Duration::from_secs(30);

pub fn default_portal_broker_socket() -> Option<PathBuf> {
    std::env::var_os("XDG_RUNTIME_DIR")
        .filter(|v| !v.is_empty())
        .map(|dir| PathBuf::from(dir).join("maraton-portal-broker/broker.sock"))
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum BrokerRequest {
    Health,
    CaptureObservation { observation_id: String },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum BrokerResponse {
    Health {
        protocol_version: u32,
        broker_uid: u32,
        session_available: bool,
        session_id_hash: String,
    },
    Observation {
        observation_id: String,
        session_id_hash: String,
        collected_at: String,
        focused_window: String,
        windows: Vec<String>,
        ui_elements: Vec<String>,
        screenshot_sha256: String,
        broker_uid: u32,
    },
    Error {
        code: String,
        message: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BrokerHealth {
    pub protocol_version: u32,
    pub broker_uid: u32,
    pub session_available: bool,
    pub session_id_hash: String,
}

#[derive(Debug, Clone)]
pub struct GuiPortalBrokerClient {
    socket_path: PathBuf,
    expected_uid: Option<u32>,
    timeout: Duration,
}

impl GuiPortalBrokerClient {
    pub fn new(socket_path: PathBuf, expected_uid: Option<u32>) -> Self {
        Self {
            socket_path,
            expected_uid,
            timeout: IPC_TIMEOUT,
        }
    }

    pub fn with_timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout.max(Duration::from_millis(1));
        self
    }

    pub fn expected_uid(&self) -> Option<u32> {
        self.expected_uid
    }

    pub fn from_env() -> Result<Option<Self>, VerificationError> {
        let Some(raw_socket) = std::env::var_os(GUI_PORTAL_BROKER_SOCKET_ENV) else {
            return Ok(None);
        };
        if raw_socket.is_empty() {
            return Ok(None);
        }
        let expected_uid = match std::env::var(GUI_PORTAL_BROKER_UID_ENV) {
            Ok(raw) if !raw.trim().is_empty() => {
                let parsed = raw.trim().parse::<u32>().map_err(|_| {
                    VerificationError::Security("MARATON_GUI_PORTAL_BROKER_UID geçersiz".into())
                })?;
                Some(parsed)
            }
            _ => None,
        };
        Ok(Some(Self::new(PathBuf::from(raw_socket), expected_uid)))
    }

    pub fn socket_path(&self) -> &Path {
        &self.socket_path
    }

    fn connect(&self) -> Result<(UnixStream, u32), VerificationError> {
        let stream = UnixStream::connect(&self.socket_path).map_err(|err| {
            VerificationError::Io(format!(
                "GUI portal broker bağlanamadı ({}): {err}",
                self.socket_path.display()
            ))
        })?;
        let _ = stream.set_read_timeout(Some(self.timeout));
        let _ = stream.set_write_timeout(Some(self.timeout));
        let cred = peer_credentials(&stream)?;
        if let Some(expected) = self.expected_uid {
            if cred.uid != expected {
                return Err(VerificationError::Security(format!(
                    "GUI portal broker peer UID uyuşmuyor: beklenen={expected}, gerçek={}",
                    cred.uid
                )));
            }
        }
        Ok((stream, cred.uid))
    }

    fn roundtrip(
        &self,
        request: &BrokerRequest,
    ) -> Result<(BrokerResponse, Vec<u8>, u32), VerificationError> {
        let (mut stream, peer_uid) = self.connect()?;
        if let Err(write_err) = write_frame(&mut stream, request, &[]) {
            if let Ok((BrokerResponse::Error { code, message }, _)) =
                read_frame::<BrokerResponse>(&mut stream)
            {
                return Err(error_from_code(&code, &message));
            }
            return Err(write_err);
        }
        let (response, payload): (BrokerResponse, Vec<u8>) = read_frame(&mut stream)?;
        if let BrokerResponse::Error { code, message } = &response {
            return Err(error_from_code(code, message));
        }
        Ok((response, payload, peer_uid))
    }

    pub fn health(&self) -> Result<BrokerHealth, VerificationError> {
        let (response, _, peer_uid) = self.roundtrip(&BrokerRequest::Health)?;
        match response {
            BrokerResponse::Health {
                protocol_version,
                broker_uid,
                session_available,
                session_id_hash,
            } => {
                if protocol_version != GUI_PORTAL_BROKER_PROTOCOL_VERSION {
                    return Err(VerificationError::Security(
                        "GUI portal broker protokol sürümü uyumsuz".into(),
                    ));
                }
                if broker_uid != peer_uid {
                    return Err(VerificationError::Security(
                        "GUI portal broker bildirilen UID ile peer UID uyuşmuyor".into(),
                    ));
                }
                Ok(BrokerHealth {
                    protocol_version,
                    broker_uid,
                    session_available,
                    session_id_hash,
                })
            }
            _ => Err(VerificationError::Invalid(
                "GUI portal broker beklenmeyen health yanıtı döndü".into(),
            )),
        }
    }

    pub fn capture_observation(
        &self,
        observation_id: &str,
    ) -> Result<GuiObservation, VerificationError> {
        validate_observation_id(observation_id)?;
        let (response, payload, peer_uid) = self.roundtrip(&BrokerRequest::CaptureObservation {
            observation_id: observation_id.to_string(),
        })?;
        match response {
            BrokerResponse::Observation {
                observation_id: returned_id,
                session_id_hash,
                collected_at,
                focused_window,
                windows,
                ui_elements,
                screenshot_sha256,
                broker_uid,
            } => {
                if returned_id != observation_id {
                    return Err(VerificationError::Security(
                        "portal broker observation_id uyuşmuyor".into(),
                    ));
                }
                if broker_uid != peer_uid {
                    return Err(VerificationError::Security(
                        "portal broker UID uyuşmuyor".into(),
                    ));
                }
                validate_png_bytes(&payload)?;
                if sha256_hex(&payload) != screenshot_sha256 {
                    return Err(VerificationError::Security(
                        "portal broker screenshot hash uyuşmuyor".into(),
                    ));
                }
                let observation = GuiObservation {
                    session_id_hash,
                    collected_at,
                    focused_window,
                    windows,
                    ui_elements,
                    screenshot_png: payload,
                    observation_ok: true,
                    failure_reason: None,
                };
                validate_observation(&observation)?;
                Ok(observation)
            }
            _ => Err(VerificationError::Invalid(
                "GUI portal broker beklenmeyen observation yanıtı döndü".into(),
            )),
        }
    }
}

pub struct PortalBrokerConfig {
    pub socket_path: PathBuf,
    pub allowed_client_uids: HashSet<u32>,
    pub socket_mode: u32,
}

pub fn run_portal_broker_server(config: PortalBrokerConfig) -> Result<(), VerificationError> {
    if !gui_session_available() {
        return Err(VerificationError::NotImplemented);
    }
    if let Some(parent) = config.socket_path.parent() {
        if !parent.as_os_str().is_empty() {
            prepare_broker_runtime_dir(parent)?;
        }
    }
    remove_stale_broker_socket(&config.socket_path)?;
    let listener = UnixListener::bind(&config.socket_path)
        .map_err(|err| VerificationError::Io(format!("broker bind başarısız: {err}")))?;
    fs::set_permissions(
        &config.socket_path,
        fs::Permissions::from_mode(config.socket_mode),
    )
    .map_err(|err| VerificationError::Io(format!("broker socket izni ayarlanamadı: {err}")))?;

    for incoming in listener.incoming() {
        let stream = match incoming {
            Ok(stream) => stream,
            Err(_) => continue,
        };
        let _ = handle_broker_connection(stream, &config, observe_via_memfd);
    }
    Ok(())
}

pub fn handle_broker_connection<F>(
    mut stream: UnixStream,
    config: &PortalBrokerConfig,
    observer_fn: F,
) -> Result<(), VerificationError>
where
    F: FnOnce(&str) -> Result<GuiObservation, VerificationError>,
{
    let _ = stream.set_read_timeout(Some(IPC_TIMEOUT));
    let _ = stream.set_write_timeout(Some(IPC_TIMEOUT));
    let cred = peer_credentials(&stream)?;
    if !config.allowed_client_uids.contains(&cred.uid) {
        let resp = BrokerResponse::Error {
            code: "security".into(),
            message: format!("yetkisiz portal broker istemci UID: {}", cred.uid),
        };
        let _ = write_frame(&mut stream, &resp, &[]);
        linger_rejected_ipc_connection(stream);
        return Err(VerificationError::Security(format!(
            "yetkisiz portal broker istemci UID: {}",
            cred.uid
        )));
    }
    let (request, _payload): (BrokerRequest, Vec<u8>) = match read_frame(&mut stream) {
        Ok(frame) => frame,
        Err(err) => {
            let resp = err_response(&err);
            let _ = write_frame(&mut stream, &resp, &[]);
            return Err(err);
        }
    };
    let my_uid = current_uid();
    let (response, payload) = match request {
        BrokerRequest::Health => (
            BrokerResponse::Health {
                protocol_version: GUI_PORTAL_BROKER_PROTOCOL_VERSION,
                broker_uid: my_uid,
                session_available: gui_session_available(),
                session_id_hash: session_id_hash(),
            },
            Vec::new(),
        ),
        BrokerRequest::CaptureObservation { observation_id } => {
            if let Err(err) = validate_observation_id(&observation_id) {
                (err_response(&err), Vec::new())
            } else {
                match observer_fn(&observation_id) {
                    Ok(obs) => match validate_observation(&obs) {
                        Ok(()) => {
                            let hash = sha256_hex(&obs.screenshot_png);
                            (
                                BrokerResponse::Observation {
                                    observation_id,
                                    session_id_hash: obs.session_id_hash,
                                    collected_at: obs.collected_at,
                                    focused_window: obs.focused_window,
                                    windows: obs.windows,
                                    ui_elements: obs.ui_elements,
                                    screenshot_sha256: hash,
                                    broker_uid: my_uid,
                                },
                                obs.screenshot_png,
                            )
                        }
                        Err(err) => (err_response(&err), Vec::new()),
                    },
                    Err(err) => (err_response(&err), Vec::new()),
                }
            }
        }
    };
    write_frame(&mut stream, &response, &payload)
}

fn write_frame<T: Serialize>(
    stream: &mut UnixStream,
    header: &T,
    payload: &[u8],
) -> Result<(), VerificationError> {
    let header_bytes = serde_json::to_vec(header)
        .map_err(|_| VerificationError::Invalid("broker IPC header serileştirilemedi".into()))?;
    if header_bytes.len() > MAX_HEADER_BYTES {
        return Err(VerificationError::Invalid(
            "broker IPC header çok büyük".into(),
        ));
    }
    if payload.len() > GUI_SCREENSHOT_BYTE_LIMIT {
        return Err(VerificationError::Invalid(
            "broker IPC payload çok büyük".into(),
        ));
    }
    let header_len = (header_bytes.len() as u32).to_be_bytes();
    let payload_len = (payload.len() as u32).to_be_bytes();
    stream
        .write_all(&header_len)
        .and_then(|_| stream.write_all(&header_bytes))
        .and_then(|_| stream.write_all(&payload_len))
        .and_then(|_| {
            if !payload.is_empty() {
                stream.write_all(payload)
            } else {
                Ok(())
            }
        })
        .and_then(|_| stream.flush())
        .map_err(|err| VerificationError::Io(format!("broker IPC yazma hatası: {err}")))
}

fn read_frame<T: for<'de> Deserialize<'de>>(
    stream: &mut UnixStream,
) -> Result<(T, Vec<u8>), VerificationError> {
    let mut header_len_buf = [0u8; 4];
    stream
        .read_exact(&mut header_len_buf)
        .map_err(|err| VerificationError::Io(format!("broker IPC header okunamadı: {err}")))?;
    let header_len = u32::from_be_bytes(header_len_buf) as usize;
    if header_len == 0 || header_len > MAX_HEADER_BYTES {
        return Err(VerificationError::Security(
            "broker IPC header uzunluğu sınır dışında".into(),
        ));
    }
    let mut header_bytes = vec![0u8; header_len];
    stream
        .read_exact(&mut header_bytes)
        .map_err(|err| VerificationError::Io(format!("broker IPC header okunamadı: {err}")))?;
    let header: T = serde_json::from_slice(&header_bytes)
        .map_err(|_| VerificationError::Invalid("broker IPC header JSON bozuk".into()))?;
    let mut payload_len_buf = [0u8; 4];
    stream
        .read_exact(&mut payload_len_buf)
        .map_err(|err| VerificationError::Io(format!("broker IPC payload okunamadı: {err}")))?;
    let payload_len = u32::from_be_bytes(payload_len_buf) as usize;
    if payload_len > GUI_SCREENSHOT_BYTE_LIMIT {
        return Err(VerificationError::Security(
            "broker IPC payload uzunluğu sınır dışında".into(),
        ));
    }
    let mut payload = vec![0u8; payload_len];
    if payload_len > 0 {
        stream
            .read_exact(&mut payload)
            .map_err(|err| VerificationError::Io(format!("broker IPC payload okunamadı: {err}")))?;
    }
    Ok((header, payload))
}

fn current_uid() -> u32 {
    unsafe { libc::geteuid() }
}

fn prepare_broker_runtime_dir(parent: &Path) -> Result<(), VerificationError> {
    match fs::symlink_metadata(parent) {
        Ok(meta) => {
            if meta.file_type().is_symlink() || !meta.is_dir() {
                return Err(VerificationError::Security(
                    "broker runtime dizini güvenilir değil".into(),
                ));
            }
            if meta.uid() != current_uid() {
                return Err(VerificationError::Security(
                    "broker runtime dizini sahibi geçersiz".into(),
                ));
            }
        }
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            fs::create_dir_all(parent)
                .map_err(|err| VerificationError::Io(format!("broker dizini hatası: {err}")))?;
        }
        Err(err) => {
            return Err(VerificationError::Io(format!(
                "broker dizini hatası: {err}"
            )));
        }
    }
    fs::set_permissions(parent, fs::Permissions::from_mode(0o700))
        .map_err(|err| VerificationError::Io(format!("broker dizin izni hatası: {err}")))?;
    let meta = fs::symlink_metadata(parent)
        .map_err(|err| VerificationError::Io(format!("broker dizini hatası: {err}")))?;
    if meta.file_type().is_symlink()
        || !meta.is_dir()
        || meta.uid() != current_uid()
        || (meta.mode() & 0o777) != 0o700
    {
        return Err(VerificationError::Security(
            "broker runtime dizini doğrulanamadı".into(),
        ));
    }
    Ok(())
}

fn remove_stale_broker_socket(socket_path: &Path) -> Result<(), VerificationError> {
    let meta = match fs::symlink_metadata(socket_path) {
        Ok(meta) => meta,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(err) => {
            return Err(VerificationError::Io(format!(
                "eski broker socket okunamadı: {err}"
            )));
        }
    };
    if meta.file_type().is_symlink() || !meta.file_type().is_socket() {
        return Err(VerificationError::Security(
            "eski broker socket yolu güvenilir değil".into(),
        ));
    }
    if meta.uid() != current_uid() {
        return Err(VerificationError::Security(
            "eski broker socket sahibi geçersiz".into(),
        ));
    }
    fs::remove_file(socket_path)
        .map_err(|err| VerificationError::Io(format!("eski broker socket silinemedi: {err}")))?;
    Ok(())
}

fn error_code(err: &VerificationError) -> &'static str {
    match err {
        VerificationError::Security(_) => "security",
        VerificationError::Rejected(_) => "rejected",
        VerificationError::Invalid(_) => "invalid",
        VerificationError::NotImplemented => "not_implemented",
        VerificationError::Io(_) => "io",
        _ => "error",
    }
}

fn err_response(err: &VerificationError) -> BrokerResponse {
    BrokerResponse::Error {
        code: error_code(err).into(),
        message: err.to_string(),
    }
}

fn error_from_code(code: &str, message: &str) -> VerificationError {
    match code {
        "security" => VerificationError::Security(message.into()),
        "rejected" => VerificationError::Rejected(message.into()),
        "invalid" => VerificationError::Invalid(message.into()),
        "not_implemented" => VerificationError::NotImplemented,
        _ => VerificationError::Io(message.into()),
    }
}
