//! Bağımsız doğrulama ve kanıt motoru. Modelin tamamlandı demesi başarı sayılmaz.

mod audit;
mod collector_ipc;
mod collectors;
mod engine;
mod error;
mod gui;
mod gui_config;
mod hash;
mod portal_broker;
mod provenance;
mod store;
mod types;

pub use audit::VerificationAuditRecord;
pub use collector_ipc::{
    ensure_private_storage_dir, handle_client_connection, peer_credentials, run_collector_server,
    CollectorHealth, CollectorRequest, CollectorResponse, CollectorServerConfig,
    GuiCollectorClient, PeerCred, StoredObservation, DEFAULT_GUI_COLLECTOR_SOCKET,
    GUI_COLLECTOR_PROTOCOL_VERSION, GUI_COLLECTOR_SOCKET_ENV, GUI_COLLECTOR_UID_ENV,
};
pub use collectors::{
    resolve_in_scope, BrowserEvidenceCollector, BrowserEvidenceModel, CommandEvidenceCollector,
    EvidenceCollector, FileEvidenceCollector, GuiEvidenceCollector, GuiEvidenceModel,
    GUI_COLLECTOR_PHASE, GUI_CONTROL_PHASE,
};
pub use engine::{UnimplementedVerifier, VerificationEngine, Verifier};
pub use error::VerificationError;
pub use gui::{
    detect_gui_orphans, gui_session_available, scan_gui_workspaces, GuiObservation, GuiObserver,
    GuiWorkspaceScan, LiveGuiObserver,
};
#[cfg(any(test, feature = "test-support"))]
pub use gui::{FakeGuiObserver, HelperLaunchObserver};
pub use gui_config::{
    default_app_config_path, default_gui_runtime_config_path, load_gui_runtime_config,
    load_gui_runtime_config_layers, GuiRuntimeConfig, GUI_OBSERVATION_TIMEOUT_MS_DEFAULT,
    MARATON_APP_CONFIG_ENV, MARATON_GUI_RUNTIME_CONFIG_ENV,
};
pub use hash::sha256_hex;
pub use portal_broker::{
    default_portal_broker_socket, handle_broker_connection, run_portal_broker_server, BrokerHealth,
    BrokerRequest, BrokerResponse, GuiPortalBrokerClient, PortalBrokerConfig,
    GUI_PORTAL_BROKER_PROTOCOL_VERSION, GUI_PORTAL_BROKER_SOCKET_ENV, GUI_PORTAL_BROKER_UID_ENV,
};
pub use store::{EvidenceStore, EVIDENCE_SCHEMA_VERSION};
pub use types::now_rfc3339;
pub use types::{
    trusted_collector, untrusted_source, Evidence, EvidenceType, IntegrityStatus,
    VerificationRequest, VerificationResult, VerificationRule, VerificationStatus,
};
