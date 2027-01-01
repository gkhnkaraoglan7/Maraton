//! Unix domain socket IPC protocol and server/client for the separate-UID
//! GUI Evidence Collector daemon (`maraton-gui-collector`).
//!
//! Security boundary:
//! - The collector daemon runs under a dedicated host UID (e.g. `maraton-collector`),
//!   owning a private `0700` storage directory that the main app UID cannot access.
//! - The client connects over a Unix domain socket and verifies the server's peer UID
//!   via `SO_PEERCRED`. In production (`require_distinct_uid = true`), a server running
//!   with the same UID as the client is rejected.
//! - The server verifies the client's peer UID via `SO_PEERCRED` against an explicit
//!   allowlist (`--allow-uid`). An empty allowlist is fail-closed: the daemon
//!   refuses to start and accepted connections are rejected.
//! - Frames are strictly bounded: header JSON <= 64 KiB, binary payload <= 16 MiB.

use crate::error::VerificationError;
use crate::gui::{
    validate_observation_id, validate_png_bytes, GUI_SCREENSHOT_BYTE_LIMIT, GUI_SCREENSHOT_NAME,
};
use crate::hash::sha256_hex;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::ffi::CString;
use std::fs::{self, File};
use std::io::{Read, Write};
use std::net::Shutdown;
use std::os::fd::{AsRawFd, FromRawFd};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{FileTypeExt, MetadataExt, PermissionsExt};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

const REJECTED_IPC_DRAIN_TIMEOUT: Duration = Duration::from_secs(2);
const REJECTED_IPC_DRAIN_LIMIT: usize = 32;
static REJECTED_IPC_DRAINS: AtomicUsize = AtomicUsize::new(0);

pub const GUI_COLLECTOR_PROTOCOL_VERSION: u32 = 1;
pub const DEFAULT_GUI_COLLECTOR_SOCKET: &str = "/run/maraton-gui-collector/collector.sock";
pub const GUI_COLLECTOR_SOCKET_ENV: &str = "MARATON_GUI_COLLECTOR_SOCKET";
pub const GUI_COLLECTOR_UID_ENV: &str = "MARATON_GUI_COLLECTOR_UID";
pub const MAX_HEADER_BYTES: usize = 64 * 1024;
const IPC_TIMEOUT: Duration = Duration::from_secs(10);
const DIR_MODE: u32 = 0o700;
const FILE_MODE: u32 = 0o600;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PeerCred {
    pub pid: i32,
    pub uid: u32,
    pub gid: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum CollectorRequest {
    Health,
    StoreObservation {
        observation_id: String,
        task_id: String,
        session_id_hash: String,
        collected_at: String,
    },
    ReadScreenshot {
        observation_id: String,
    },
    DeleteObservation {
        observation_id: String,
    },
    ListObservations,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum CollectorResponse {
    Health {
        protocol_version: u32,
        collector_uid: u32,
        observations_count: usize,
    },
    Stored {
        observation_id: String,
        screenshot_sha256: String,
        storage_ref: String,
        collector_uid: u32,
    },
    Screenshot {
        observation_id: String,
        screenshot_sha256: String,
        collector_uid: u32,
    },
    Deleted {
        observation_id: String,
    },
    Observations {
        observation_ids: Vec<String>,
        orphans: Vec<String>,
    },
    Error {
        code: String,
        message: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CollectorHealth {
    pub protocol_version: u32,
    pub collector_uid: u32,
    pub observations_count: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredObservation {
    pub observation_id: String,
    pub screenshot_sha256: String,
    pub storage_ref: String,
    pub collector_uid: u32,
}

#[derive(Debug, Clone)]
pub struct GuiCollectorClient {
    socket_path: PathBuf,
    expected_uid: Option<u32>,
    require_distinct_uid: bool,
}

impl GuiCollectorClient {
    /// Create a production client that strictly requires the collector daemon
    /// to run under a different host UID than the caller.
    pub fn new(socket_path: PathBuf, expected_uid: Option<u32>) -> Self {
        Self {
            socket_path,
            expected_uid,
            require_distinct_uid: true,
        }
    }

    /// Resolve a client from environment variables.
    /// Returns `Ok(None)` when no collector socket is configured.
    pub fn from_env() -> Result<Option<Self>, VerificationError> {
        let Some(raw_socket) = std::env::var_os(GUI_COLLECTOR_SOCKET_ENV) else {
            return Ok(None);
        };
        if raw_socket.is_empty() {
            return Ok(None);
        }
        let expected_uid = match std::env::var(GUI_COLLECTOR_UID_ENV) {
            Ok(raw) if !raw.trim().is_empty() => {
                let parsed = raw.trim().parse::<u32>().map_err(|_| {
                    VerificationError::Security("MARATON_GUI_COLLECTOR_UID geçersiz".into())
                })?;
                Some(parsed)
            }
            _ => None,
        };
        Ok(Some(Self::new(PathBuf::from(raw_socket), expected_uid)))
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn for_testing(
        socket_path: PathBuf,
        expected_uid: Option<u32>,
        require_distinct_uid: bool,
    ) -> Self {
        Self {
            socket_path,
            expected_uid,
            require_distinct_uid,
        }
    }

    pub fn socket_path(&self) -> &Path {
        &self.socket_path
    }

    pub fn expected_uid(&self) -> Option<u32> {
        self.expected_uid
    }

    pub fn collector_ref(observation_id: &str) -> String {
        format!("collector://gui/{observation_id}/{GUI_SCREENSHOT_NAME}")
    }

    pub fn parse_collector_ref(storage_ref: &str) -> Option<&str> {
        let rest = storage_ref.strip_prefix("collector://gui/")?;
        let observation_id = rest.strip_suffix(&format!("/{GUI_SCREENSHOT_NAME}"))?;
        if validate_observation_id(observation_id).is_ok() {
            Some(observation_id)
        } else {
            None
        }
    }

    fn connect(&self) -> Result<(UnixStream, PeerCred), VerificationError> {
        let stream = UnixStream::connect(&self.socket_path).map_err(|err| {
            VerificationError::Io(format!(
                "GUI collector socket bağlanamadı ({}): {err}",
                self.socket_path.display()
            ))
        })?;
        let _ = stream.set_read_timeout(Some(IPC_TIMEOUT));
        let _ = stream.set_write_timeout(Some(IPC_TIMEOUT));
        let cred = peer_credentials(&stream)?;
        let my_uid = current_uid();
        if self.require_distinct_uid && cred.uid == my_uid {
            return Err(VerificationError::Security(
                "GUI collector ana uygulama ile aynı UID üzerinde çalışıyor; izolasyon reddedildi"
                    .into(),
            ));
        }
        if let Some(expected) = self.expected_uid {
            if cred.uid != expected {
                return Err(VerificationError::Security(format!(
                    "GUI collector peer UID uyuşmuyor: beklenen={expected}, gerçek={}",
                    cred.uid
                )));
            }
        }
        Ok((stream, cred))
    }

    fn roundtrip(
        &self,
        request: &CollectorRequest,
        payload: &[u8],
    ) -> Result<(CollectorResponse, Vec<u8>, PeerCred), VerificationError> {
        let (mut stream, cred) = self.connect()?;
        if let Err(write_err) = write_frame(&mut stream, request, payload) {
            if let Ok((CollectorResponse::Error { code, message }, _)) =
                read_frame::<CollectorResponse>(&mut stream)
            {
                return Err(error_from_code(&code, &message));
            }
            return Err(write_err);
        }
        let (response, resp_payload): (CollectorResponse, Vec<u8>) = read_frame(&mut stream)?;
        if let CollectorResponse::Error { code, message } = &response {
            return Err(error_from_code(code, message));
        }
        Ok((response, resp_payload, cred))
    }

    pub fn health(&self) -> Result<CollectorHealth, VerificationError> {
        let (response, _, cred) = self.roundtrip(&CollectorRequest::Health, &[])?;
        match response {
            CollectorResponse::Health {
                protocol_version,
                collector_uid,
                observations_count,
            } => {
                if protocol_version != GUI_COLLECTOR_PROTOCOL_VERSION {
                    return Err(VerificationError::Security(
                        "GUI collector protokol sürümü uyumsuz".into(),
                    ));
                }
                if collector_uid != cred.uid {
                    return Err(VerificationError::Security(
                        "GUI collector bildirilen UID ile peer UID uyuşmuyor".into(),
                    ));
                }
                Ok(CollectorHealth {
                    protocol_version,
                    collector_uid,
                    observations_count,
                })
            }
            _ => Err(VerificationError::Invalid(
                "GUI collector beklenmeyen health yanıtı döndü".into(),
            )),
        }
    }

    pub fn store_observation(
        &self,
        observation_id: &str,
        task_id: &str,
        session_id_hash: &str,
        collected_at: &str,
        screenshot_png: &[u8],
    ) -> Result<StoredObservation, VerificationError> {
        validate_observation_id(observation_id)?;
        validate_png_bytes(screenshot_png)?;
        let expected_hash = sha256_hex(screenshot_png);
        let (response, _, cred) = self.roundtrip(
            &CollectorRequest::StoreObservation {
                observation_id: observation_id.to_string(),
                task_id: task_id.to_string(),
                session_id_hash: session_id_hash.to_string(),
                collected_at: collected_at.to_string(),
            },
            screenshot_png,
        )?;
        match response {
            CollectorResponse::Stored {
                observation_id: returned_id,
                screenshot_sha256,
                storage_ref,
                collector_uid,
            } => {
                if returned_id != observation_id {
                    return Err(VerificationError::Security(
                        "GUI collector observation_id uyuşmuyor".into(),
                    ));
                }
                if collector_uid != cred.uid {
                    return Err(VerificationError::Security(
                        "GUI collector UID uyuşmuyor".into(),
                    ));
                }
                if screenshot_sha256 != expected_hash {
                    return Err(VerificationError::Security(
                        "GUI collector screenshot hash uyuşmuyor".into(),
                    ));
                }
                if storage_ref != Self::collector_ref(observation_id) {
                    return Err(VerificationError::Security(
                        "GUI collector storage_ref geçersiz".into(),
                    ));
                }
                Ok(StoredObservation {
                    observation_id: returned_id,
                    screenshot_sha256,
                    storage_ref,
                    collector_uid,
                })
            }
            _ => Err(VerificationError::Invalid(
                "GUI collector beklenmeyen store yanıtı döndü".into(),
            )),
        }
    }

    pub fn read_screenshot(&self, observation_id: &str) -> Result<Vec<u8>, VerificationError> {
        validate_observation_id(observation_id)?;
        let (response, payload, cred) = self.roundtrip(
            &CollectorRequest::ReadScreenshot {
                observation_id: observation_id.to_string(),
            },
            &[],
        )?;
        match response {
            CollectorResponse::Screenshot {
                observation_id: returned_id,
                screenshot_sha256,
                collector_uid,
            } => {
                if returned_id != observation_id || collector_uid != cred.uid {
                    return Err(VerificationError::Security(
                        "GUI collector screenshot kimliği uyuşmuyor".into(),
                    ));
                }
                validate_png_bytes(&payload)?;
                if sha256_hex(&payload) != screenshot_sha256 {
                    return Err(VerificationError::Security(
                        "GUI collector screenshot bütünlüğü bozuk".into(),
                    ));
                }
                Ok(payload)
            }
            _ => Err(VerificationError::Invalid(
                "GUI collector beklenmeyen read yanıtı döndü".into(),
            )),
        }
    }

    pub fn delete_observation(&self, observation_id: &str) -> Result<(), VerificationError> {
        validate_observation_id(observation_id)?;
        let (response, _, _) = self.roundtrip(
            &CollectorRequest::DeleteObservation {
                observation_id: observation_id.to_string(),
            },
            &[],
        )?;
        match response {
            CollectorResponse::Deleted {
                observation_id: returned_id,
            } if returned_id == observation_id => Ok(()),
            _ => Err(VerificationError::Invalid(
                "GUI collector beklenmeyen delete yanıtı döndü".into(),
            )),
        }
    }

    pub fn list_observations(&self) -> Result<(Vec<String>, Vec<String>), VerificationError> {
        let (response, _, _) = self.roundtrip(&CollectorRequest::ListObservations, &[])?;
        match response {
            CollectorResponse::Observations {
                observation_ids,
                orphans,
            } => Ok((observation_ids, orphans)),
            _ => Err(VerificationError::Invalid(
                "GUI collector beklenmeyen list yanıtı döndü".into(),
            )),
        }
    }
}

/// Configuration for the `maraton-gui-collector` daemon server.
#[derive(Debug, Clone)]
pub struct CollectorServerConfig {
    pub socket_path: PathBuf,
    pub storage_dir: PathBuf,
    pub allowed_client_uids: HashSet<u32>,
    pub socket_mode: u32,
}

/// Run the collector daemon loop until interrupted.
pub fn run_collector_server(config: CollectorServerConfig) -> Result<(), VerificationError> {
    if config.allowed_client_uids.is_empty() {
        return Err(VerificationError::Security(
            "collector allowlist boş; --allow-uid zorunludur".into(),
        ));
    }
    ensure_private_storage_dir(&config.storage_dir)?;
    if let Some(parent) = config.socket_path.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent)
                .map_err(|err| VerificationError::Io(format!("socket dizini açılamadı: {err}")))?;
        }
    }
    match fs::symlink_metadata(&config.socket_path) {
        Ok(meta) => {
            if meta.file_type().is_symlink() || !meta.file_type().is_socket() {
                return Err(VerificationError::Security(
                    "eski collector socket yolu güvenilir değil".into(),
                ));
            }
            if meta.uid() != current_uid() {
                return Err(VerificationError::Security(
                    "eski collector socket sahibi geçersiz".into(),
                ));
            }
            fs::remove_file(&config.socket_path)
                .map_err(|err| VerificationError::Io(format!("eski socket silinemedi: {err}")))?;
        }
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
        Err(err) => {
            return Err(VerificationError::Io(format!(
                "eski collector socket okunamadı: {err}"
            )));
        }
    }
    let listener = UnixListener::bind(&config.socket_path)
        .map_err(|err| VerificationError::Io(format!("socket bind başarısız: {err}")))?;
    fs::set_permissions(
        &config.socket_path,
        fs::Permissions::from_mode(config.socket_mode),
    )
    .map_err(|err| VerificationError::Io(format!("socket izni ayarlanamadı: {err}")))?;

    for incoming in listener.incoming() {
        let stream = match incoming {
            Ok(stream) => stream,
            Err(_) => continue,
        };
        let _ = handle_client_connection(stream, &config);
    }
    Ok(())
}

/// Handle a single IPC request on an accepted Unix socket connection.
pub fn handle_client_connection(
    mut stream: UnixStream,
    config: &CollectorServerConfig,
) -> Result<(), VerificationError> {
    let _ = stream.set_read_timeout(Some(IPC_TIMEOUT));
    let _ = stream.set_write_timeout(Some(IPC_TIMEOUT));
    let cred = peer_credentials(&stream)?;
    if config.allowed_client_uids.is_empty() || !config.allowed_client_uids.contains(&cred.uid) {
        let resp = CollectorResponse::Error {
            code: "security".into(),
            message: format!("yetkisiz istemci UID: {}", cred.uid),
        };
        let _ = write_frame(&mut stream, &resp, &[]);
        linger_rejected_ipc_connection(stream);
        return Err(VerificationError::Security(format!(
            "yetkisiz istemci UID: {}",
            cred.uid
        )));
    }
    let (request, payload): (CollectorRequest, Vec<u8>) = match read_frame(&mut stream) {
        Ok(frame) => frame,
        Err(err) => {
            let resp = CollectorResponse::Error {
                code: error_code(&err).into(),
                message: err.to_string(),
            };
            let _ = write_frame(&mut stream, &resp, &[]);
            return Err(err);
        }
    };
    let (response, resp_payload) = process_request(&config.storage_dir, request, &payload);
    write_frame(&mut stream, &response, &resp_payload)
}

fn process_request(
    storage_dir: &Path,
    request: CollectorRequest,
    payload: &[u8],
) -> (CollectorResponse, Vec<u8>) {
    let my_uid = current_uid();
    match request {
        CollectorRequest::Health => match list_storage_entries(storage_dir) {
            Ok((ids, _)) => (
                CollectorResponse::Health {
                    protocol_version: GUI_COLLECTOR_PROTOCOL_VERSION,
                    collector_uid: my_uid,
                    observations_count: ids.len(),
                },
                Vec::new(),
            ),
            Err(err) => (err_response(&err), Vec::new()),
        },
        CollectorRequest::StoreObservation {
            observation_id,
            task_id,
            session_id_hash,
            collected_at,
        } => {
            if let Err(err) = validate_store_fields(
                &observation_id,
                &task_id,
                &session_id_hash,
                &collected_at,
                payload,
            ) {
                return (err_response(&err), Vec::new());
            }
            match store_screenshot_private(storage_dir, &observation_id, payload) {
                Ok(screenshot_sha256) => (
                    CollectorResponse::Stored {
                        storage_ref: GuiCollectorClient::collector_ref(&observation_id),
                        observation_id,
                        screenshot_sha256,
                        collector_uid: my_uid,
                    },
                    Vec::new(),
                ),
                Err(err) => (err_response(&err), Vec::new()),
            }
        }
        CollectorRequest::ReadScreenshot { observation_id } => {
            if let Err(err) = validate_observation_id(&observation_id) {
                return (err_response(&err), Vec::new());
            }
            match read_screenshot_private(storage_dir, &observation_id) {
                Ok(bytes) => (
                    CollectorResponse::Screenshot {
                        observation_id,
                        screenshot_sha256: sha256_hex(&bytes),
                        collector_uid: my_uid,
                    },
                    bytes,
                ),
                Err(err) => (err_response(&err), Vec::new()),
            }
        }
        CollectorRequest::DeleteObservation { observation_id } => {
            if let Err(err) = validate_observation_id(&observation_id) {
                return (err_response(&err), Vec::new());
            }
            match delete_observation_private(storage_dir, &observation_id) {
                Ok(()) => (CollectorResponse::Deleted { observation_id }, Vec::new()),
                Err(err) => (err_response(&err), Vec::new()),
            }
        }
        CollectorRequest::ListObservations => match list_storage_entries(storage_dir) {
            Ok((observation_ids, orphans)) => (
                CollectorResponse::Observations {
                    observation_ids,
                    orphans,
                },
                Vec::new(),
            ),
            Err(err) => (err_response(&err), Vec::new()),
        },
    }
}

fn validate_store_fields(
    observation_id: &str,
    task_id: &str,
    session_id_hash: &str,
    collected_at: &str,
    payload: &[u8],
) -> Result<(), VerificationError> {
    validate_observation_id(observation_id)?;
    if task_id.trim().is_empty() {
        return Err(VerificationError::Invalid("task_id boş olamaz".into()));
    }
    if session_id_hash.len() != 64 || !session_id_hash.chars().all(|ch| ch.is_ascii_hexdigit()) {
        return Err(VerificationError::Invalid(
            "session_id_hash geçersiz".into(),
        ));
    }
    if collected_at.trim().is_empty() {
        return Err(VerificationError::Invalid("collected_at boş olamaz".into()));
    }
    validate_png_bytes(payload)?;
    Ok(())
}

pub fn ensure_private_storage_dir(storage_dir: &Path) -> Result<(), VerificationError> {
    match fs::symlink_metadata(storage_dir) {
        Ok(meta) => {
            if meta.file_type().is_symlink() || !meta.is_dir() {
                return Err(VerificationError::Security(
                    "collector depolama yolu normal dizin değil".into(),
                ));
            }
            if meta.uid() != current_uid() {
                return Err(VerificationError::Security(
                    "collector depolama dizini bu UID'ye ait değil".into(),
                ));
            }
            if (meta.permissions().mode() & 0o777) != DIR_MODE {
                fs::set_permissions(storage_dir, fs::Permissions::from_mode(DIR_MODE))
                    .map_err(|err| VerificationError::Io(format!("dizin izni hatası: {err}")))?;
            }
            Ok(())
        }
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            fs::create_dir_all(storage_dir)
                .map_err(|err| VerificationError::Io(format!("depolama dizini hatası: {err}")))?;
            fs::set_permissions(storage_dir, fs::Permissions::from_mode(DIR_MODE))
                .map_err(|err| VerificationError::Io(format!("dizin izni hatası: {err}")))?;
            Ok(())
        }
        Err(err) => Err(VerificationError::Io(format!(
            "depolama dizini okunamadı: {err}"
        ))),
    }
}

fn store_screenshot_private(
    storage_dir: &Path,
    observation_id: &str,
    png_bytes: &[u8],
) -> Result<String, VerificationError> {
    let parent = open_private_dir(storage_dir)?;
    let obs_c = CString::new(observation_id)
        .map_err(|_| VerificationError::Security("observation_id geçersiz".into()))?;
    let rc = unsafe { libc::mkdirat(parent.as_raw_fd(), obs_c.as_ptr(), DIR_MODE as libc::mode_t) };
    if rc != 0 {
        let err = std::io::Error::last_os_error();
        if err.raw_os_error() == Some(libc::EEXIST) {
            return Err(VerificationError::Security(
                "observation dizini zaten var".into(),
            ));
        }
        return Err(VerificationError::Io(
            "collector observation dizini oluşturulamadı".into(),
        ));
    }
    let dir_fd = unsafe {
        libc::openat(
            parent.as_raw_fd(),
            obs_c.as_ptr(),
            libc::O_RDONLY | libc::O_DIRECTORY | libc::O_CLOEXEC | libc::O_NOFOLLOW,
        )
    };
    if dir_fd < 0 {
        let _ = unsafe { libc::unlinkat(parent.as_raw_fd(), obs_c.as_ptr(), libc::AT_REMOVEDIR) };
        return Err(VerificationError::Io(
            "collector observation dizini açılamadı".into(),
        ));
    }
    let dir = unsafe { File::from_raw_fd(dir_fd) };
    let shot_c = CString::new(GUI_SCREENSHOT_NAME).expect("static screenshot name");
    let shot_fd = unsafe {
        libc::openat(
            dir.as_raw_fd(),
            shot_c.as_ptr(),
            libc::O_WRONLY | libc::O_CREAT | libc::O_EXCL | libc::O_CLOEXEC | libc::O_NOFOLLOW,
            FILE_MODE as libc::c_uint,
        )
    };
    if shot_fd < 0 {
        let _ = unsafe { libc::unlinkat(parent.as_raw_fd(), obs_c.as_ptr(), libc::AT_REMOVEDIR) };
        return Err(VerificationError::Security(
            "collector screenshot dosyası oluşturulamadı".into(),
        ));
    }
    let mut file = unsafe { File::from_raw_fd(shot_fd) };
    let write_res = file
        .write_all(png_bytes)
        .and_then(|_| file.sync_all())
        .map_err(|_| VerificationError::Io("collector screenshot yazılamadı".into()));
    if let Err(err) = write_res {
        let _ = unsafe { libc::unlinkat(dir.as_raw_fd(), shot_c.as_ptr(), 0) };
        let _ = unsafe { libc::unlinkat(parent.as_raw_fd(), obs_c.as_ptr(), libc::AT_REMOVEDIR) };
        return Err(err);
    }
    Ok(sha256_hex(png_bytes))
}

fn read_screenshot_private(
    storage_dir: &Path,
    observation_id: &str,
) -> Result<Vec<u8>, VerificationError> {
    let parent = open_private_dir(storage_dir)?;
    let obs_c = CString::new(observation_id)
        .map_err(|_| VerificationError::Security("observation_id geçersiz".into()))?;
    let dir_fd = unsafe {
        libc::openat(
            parent.as_raw_fd(),
            obs_c.as_ptr(),
            libc::O_RDONLY | libc::O_DIRECTORY | libc::O_CLOEXEC | libc::O_NOFOLLOW,
        )
    };
    if dir_fd < 0 {
        return Err(VerificationError::Rejected(
            "collector observation bulunamadı".into(),
        ));
    }
    let dir = unsafe { File::from_raw_fd(dir_fd) };
    let shot_c = CString::new(GUI_SCREENSHOT_NAME).expect("static screenshot name");
    let shot_fd = unsafe {
        libc::openat(
            dir.as_raw_fd(),
            shot_c.as_ptr(),
            libc::O_RDONLY | libc::O_CLOEXEC | libc::O_NOFOLLOW,
        )
    };
    if shot_fd < 0 {
        return Err(VerificationError::Rejected(
            "collector screenshot bulunamadı".into(),
        ));
    }
    let mut file = unsafe { File::from_raw_fd(shot_fd) };
    let meta = file
        .metadata()
        .map_err(|_| VerificationError::Io("collector screenshot metadata hatası".into()))?;
    if !meta.is_file()
        || meta.nlink() != 1
        || meta.uid() != current_uid()
        || (meta.mode() & 0o777) != FILE_MODE
    {
        return Err(VerificationError::Security(
            "collector screenshot bütünlük veya izin hatası".into(),
        ));
    }
    if meta.len() as usize > GUI_SCREENSHOT_BYTE_LIMIT {
        return Err(VerificationError::Rejected(
            "collector screenshot boyut sınırını aşıyor".into(),
        ));
    }
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes)
        .map_err(|_| VerificationError::Io("collector screenshot okunamadı".into()))?;
    validate_png_bytes(&bytes)?;
    Ok(bytes)
}

fn delete_observation_private(
    storage_dir: &Path,
    observation_id: &str,
) -> Result<(), VerificationError> {
    let parent = open_private_dir(storage_dir)?;
    let obs_c = CString::new(observation_id)
        .map_err(|_| VerificationError::Security("observation_id geçersiz".into()))?;
    let dir_fd = unsafe {
        libc::openat(
            parent.as_raw_fd(),
            obs_c.as_ptr(),
            libc::O_RDONLY | libc::O_DIRECTORY | libc::O_CLOEXEC | libc::O_NOFOLLOW,
        )
    };
    if dir_fd < 0 {
        let err = std::io::Error::last_os_error();
        if err.raw_os_error() == Some(libc::ENOENT) {
            return Ok(());
        }
        return Err(VerificationError::Security(
            "collector observation dizini açılamadı".into(),
        ));
    }
    let dir = unsafe { File::from_raw_fd(dir_fd) };
    let shot_c = CString::new(GUI_SCREENSHOT_NAME).expect("static screenshot name");
    let rc = unsafe { libc::unlinkat(dir.as_raw_fd(), shot_c.as_ptr(), 0) };
    if rc != 0 {
        let err = std::io::Error::last_os_error();
        if err.raw_os_error() != Some(libc::ENOENT) {
            return Err(VerificationError::Io(
                "collector screenshot silinemedi".into(),
            ));
        }
    }
    let rc = unsafe { libc::unlinkat(parent.as_raw_fd(), obs_c.as_ptr(), libc::AT_REMOVEDIR) };
    if rc != 0 {
        let err = std::io::Error::last_os_error();
        if err.raw_os_error() != Some(libc::ENOENT) {
            return Err(VerificationError::Io(
                "collector observation dizini silinemedi".into(),
            ));
        }
    }
    Ok(())
}

fn list_storage_entries(
    storage_dir: &Path,
) -> Result<(Vec<String>, Vec<String>), VerificationError> {
    let mut ids = Vec::new();
    let mut orphans = Vec::new();
    let entries = fs::read_dir(storage_dir)
        .map_err(|err| VerificationError::Io(format!("collector dizini okunamadı: {err}")))?;
    for entry in entries {
        let entry = entry.map_err(|_| VerificationError::Io("collector girdi hatası".into()))?;
        let name = entry.file_name();
        let Some(name_str) = name.to_str() else {
            orphans.push(entry.path().display().to_string());
            continue;
        };
        if validate_observation_id(name_str).is_err() {
            orphans.push(name_str.to_string());
            continue;
        }
        let meta = fs::symlink_metadata(entry.path())
            .map_err(|_| VerificationError::Io("collector girdi metadata hatası".into()))?;
        if meta.file_type().is_symlink() || !meta.is_dir() {
            orphans.push(name_str.to_string());
            continue;
        }
        let shot = entry.path().join(GUI_SCREENSHOT_NAME);
        match fs::symlink_metadata(&shot) {
            Ok(shot_meta) if shot_meta.is_file() && !shot_meta.file_type().is_symlink() => {
                ids.push(name_str.to_string());
            }
            _ => orphans.push(name_str.to_string()),
        }
    }
    ids.sort();
    orphans.sort();
    Ok((ids, orphans))
}

fn open_private_dir(path: &Path) -> Result<File, VerificationError> {
    let c_path = CString::new(path.as_os_str().as_bytes())
        .map_err(|_| VerificationError::Security("dizin yolu geçersiz".into()))?;
    let fd = unsafe {
        libc::open(
            c_path.as_ptr(),
            libc::O_RDONLY | libc::O_DIRECTORY | libc::O_CLOEXEC | libc::O_NOFOLLOW,
        )
    };
    if fd < 0 {
        return Err(VerificationError::Security(
            "collector dizini açılamadı veya symlink".into(),
        ));
    }
    let file = unsafe { File::from_raw_fd(fd) };
    let meta = file
        .metadata()
        .map_err(|_| VerificationError::Io("collector dizin metadata hatası".into()))?;
    if !meta.is_dir() || meta.uid() != current_uid() || (meta.mode() & 0o777) != DIR_MODE {
        return Err(VerificationError::Security(
            "collector dizini sahibi veya izni geçersiz".into(),
        ));
    }
    Ok(file)
}

fn write_frame<T: Serialize>(
    stream: &mut UnixStream,
    header: &T,
    payload: &[u8],
) -> Result<(), VerificationError> {
    let header_bytes = serde_json::to_vec(header)
        .map_err(|_| VerificationError::Invalid("IPC header serileştirilemedi".into()))?;
    if header_bytes.len() > MAX_HEADER_BYTES {
        return Err(VerificationError::Invalid("IPC header çok büyük".into()));
    }
    if payload.len() > GUI_SCREENSHOT_BYTE_LIMIT {
        return Err(VerificationError::Invalid("IPC payload çok büyük".into()));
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
        .map_err(|err| VerificationError::Io(format!("IPC yazma hatası: {err}")))
}

fn read_frame<T: for<'de> Deserialize<'de>>(
    stream: &mut UnixStream,
) -> Result<(T, Vec<u8>), VerificationError> {
    let mut header_len_buf = [0u8; 4];
    stream
        .read_exact(&mut header_len_buf)
        .map_err(|err| VerificationError::Io(format!("IPC header uzunluğu okunamadı: {err}")))?;
    let header_len = u32::from_be_bytes(header_len_buf) as usize;
    if header_len == 0 || header_len > MAX_HEADER_BYTES {
        return Err(VerificationError::Security(
            "IPC header uzunluğu sınır dışında".into(),
        ));
    }
    let mut header_bytes = vec![0u8; header_len];
    stream
        .read_exact(&mut header_bytes)
        .map_err(|err| VerificationError::Io(format!("IPC header okunamadı: {err}")))?;
    let header: T = serde_json::from_slice(&header_bytes)
        .map_err(|_| VerificationError::Invalid("IPC header JSON bozuk".into()))?;
    let mut payload_len_buf = [0u8; 4];
    stream
        .read_exact(&mut payload_len_buf)
        .map_err(|err| VerificationError::Io(format!("IPC payload uzunluğu okunamadı: {err}")))?;
    let payload_len = u32::from_be_bytes(payload_len_buf) as usize;
    if payload_len > GUI_SCREENSHOT_BYTE_LIMIT {
        return Err(VerificationError::Security(
            "IPC payload uzunluğu sınır dışında".into(),
        ));
    }
    let mut payload = vec![0u8; payload_len];
    if payload_len > 0 {
        stream
            .read_exact(&mut payload)
            .map_err(|err| VerificationError::Io(format!("IPC payload okunamadı: {err}")))?;
    }
    Ok((header, payload))
}

/// Keep a rejected IPC socket open until the client reads the error frame or the drain timeout.
/// Drain runs off the accept loop so a held unauthorized connection cannot stall later clients.
pub(crate) fn linger_rejected_ipc_connection(mut stream: UnixStream) {
    let previous = REJECTED_IPC_DRAINS.fetch_add(1, Ordering::AcqRel);
    if previous >= REJECTED_IPC_DRAIN_LIMIT {
        REJECTED_IPC_DRAINS.fetch_sub(1, Ordering::AcqRel);
        let _ = stream.flush();
        let _ = stream.shutdown(Shutdown::Write);
        return;
    }
    let slot = Arc::new(Mutex::new(Some(stream)));
    let slot_for_thread = Arc::clone(&slot);
    match thread::Builder::new()
        .name("maraton-ipc-reject-drain".into())
        .spawn(move || {
            if let Some(mut held) = slot_for_thread
                .lock()
                .ok()
                .and_then(|mut guard| guard.take())
            {
                finish_rejected_ipc_connection(&mut held);
            }
            REJECTED_IPC_DRAINS.fetch_sub(1, Ordering::AcqRel);
        }) {
        Ok(_) => {}
        Err(_) => {
            REJECTED_IPC_DRAINS.fetch_sub(1, Ordering::AcqRel);
            if let Some(mut held) = slot.lock().ok().and_then(|mut guard| guard.take()) {
                finish_rejected_ipc_connection(&mut held);
            }
        }
    }
}

fn finish_rejected_ipc_connection(stream: &mut UnixStream) {
    let _ = stream.flush();
    let _ = stream.shutdown(Shutdown::Write);
    let _ = stream.set_read_timeout(Some(REJECTED_IPC_DRAIN_TIMEOUT));
    let mut buf = [0u8; 512];
    loop {
        match stream.read(&mut buf) {
            Ok(0) => break,
            Ok(_) => continue,
            Err(_) => break,
        }
    }
}

pub fn peer_credentials(stream: &UnixStream) -> Result<PeerCred, VerificationError> {
    let mut cred = libc::ucred {
        pid: 0,
        uid: u32::MAX,
        gid: u32::MAX,
    };
    let mut len = std::mem::size_of::<libc::ucred>() as libc::socklen_t;
    let rc = unsafe {
        libc::getsockopt(
            stream.as_raw_fd(),
            libc::SOL_SOCKET,
            libc::SO_PEERCRED,
            (&mut cred as *mut libc::ucred).cast::<libc::c_void>(),
            &mut len,
        )
    };
    if rc != 0 || len as usize != std::mem::size_of::<libc::ucred>() {
        return Err(VerificationError::Security(
            "SO_PEERCRED doğrulanamadı".into(),
        ));
    }
    Ok(PeerCred {
        pid: cred.pid,
        uid: cred.uid,
        gid: cred.gid,
    })
}

fn current_uid() -> u32 {
    unsafe { libc::geteuid() }
}

fn error_code(err: &VerificationError) -> &'static str {
    match err {
        VerificationError::Security(_) => "security",
        VerificationError::Rejected(_) => "rejected",
        VerificationError::Invalid(_) => "invalid",
        VerificationError::Io(_) => "io",
        _ => "error",
    }
}

fn err_response(err: &VerificationError) -> CollectorResponse {
    CollectorResponse::Error {
        code: error_code(err).into(),
        message: err.to_string(),
    }
}

fn error_from_code(code: &str, message: &str) -> VerificationError {
    match code {
        "security" => VerificationError::Security(message.into()),
        "rejected" => VerificationError::Rejected(message.into()),
        "invalid" => VerificationError::Invalid(message.into()),
        _ => VerificationError::Io(message.into()),
    }
}
