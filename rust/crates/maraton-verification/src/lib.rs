//! Bağımsız doğrulama ve kanıt motoru. Modelin tamamlandı demesi başarı sayılmaz.

mod audit;
mod collectors;
mod engine;
mod error;
mod gui;
mod hash;
mod provenance;
mod store;
mod types;

pub use audit::VerificationAuditRecord;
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
pub use hash::sha256_hex;
pub use store::{EvidenceStore, EVIDENCE_SCHEMA_VERSION};
pub use types::now_rfc3339;
pub use types::{
    trusted_collector, untrusted_source, Evidence, EvidenceType, IntegrityStatus,
    VerificationRequest, VerificationResult, VerificationRule, VerificationStatus,
};
