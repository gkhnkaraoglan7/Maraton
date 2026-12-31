//! Bağımsız doğrulama ve kanıt motoru. Modelin tamamlandı demesi başarı sayılmaz.

mod audit;
mod collectors;
mod engine;
mod error;
mod hash;
mod provenance;
mod store;
mod types;

pub use audit::VerificationAuditRecord;
pub use collectors::{
    resolve_in_scope, BrowserEvidenceCollector, BrowserEvidenceModel, CommandEvidenceCollector,
    EvidenceCollector, FileEvidenceCollector, GuiEvidenceCollector, GuiEvidenceModel,
    GUI_COLLECTOR_PHASE,
};
pub use engine::{UnimplementedVerifier, VerificationEngine, Verifier};
pub use error::VerificationError;
pub use hash::sha256_hex;
pub use store::{EvidenceStore, EVIDENCE_SCHEMA_VERSION};
pub use types::{
    trusted_collector, untrusted_source, Evidence, EvidenceType, IntegrityStatus,
    VerificationRequest, VerificationResult, VerificationRule, VerificationStatus,
};
