use crate::audit::VerificationAuditRecord;
use crate::collectors::{
    resolve_in_scope, BrowserEvidenceCollector, CommandEvidenceCollector, EvidenceCollector,
    FileEvidenceCollector, GuiEvidenceCollector,
};
use crate::error::VerificationError;
use crate::hash::sha256_hex;
use crate::provenance::EvidenceProvenance;
use crate::store::EvidenceStore;
use crate::types::{
    trusted_collector, untrusted_source, Evidence, EvidenceType, IntegrityStatus,
    VerificationRequest, VerificationResult, VerificationRule, VerificationStatus,
};
use serde_json::Value;
use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

pub struct VerificationEngine {
    store: EvidenceStore,
    file_collector: FileEvidenceCollector,
    command_collector: CommandEvidenceCollector,
    browser_collector: BrowserEvidenceCollector,
    gui_collector: GuiEvidenceCollector,
}

impl VerificationEngine {
    pub fn open(root: &Path) -> Result<Self, VerificationError> {
        Self::open_with_file_scope(root, &root.join("workspace"))
    }

    pub fn open_with_file_scope(root: &Path, file_scope: &Path) -> Result<Self, VerificationError> {
        std::fs::create_dir_all(file_scope)
            .map_err(|err| VerificationError::Storage(err.to_string()))?;
        Ok(Self {
            store: EvidenceStore::open(root)?,
            file_collector: FileEvidenceCollector::new(file_scope.to_path_buf()),
            command_collector: CommandEvidenceCollector,
            browser_collector: BrowserEvidenceCollector,
            gui_collector: GuiEvidenceCollector,
        })
    }

    pub fn file_scope_root(&self) -> &Path {
        self.file_collector.scope_root()
    }

    pub fn validate_file_hash_rule(
        &self,
        relative_path: &str,
        expected_sha256: &str,
    ) -> Result<(), VerificationError> {
        validate_sha256_hex(expected_sha256)?;
        let _ = resolve_in_scope(self.file_collector.scope_root(), relative_path)?;
        Ok(())
    }

    pub fn collect_file(
        &mut self,
        task_id: &str,
        relative_path: &str,
    ) -> Result<Evidence, VerificationError> {
        match self.file_collector.collect(task_id, relative_path) {
            Ok(evidence) => {
                self.ingest_evidence(evidence.clone())?;
                self.audit(task_id, "evidence_collected", "file")?;
                Ok(evidence)
            }
            Err(error) => {
                self.audit(task_id, "evidence_rejected", &error.to_string())?;
                Err(error)
            }
        }
    }

    pub fn ingest_evidence(&mut self, evidence: Evidence) -> Result<Evidence, VerificationError> {
        self.validate_evidence(&evidence)?;
        self.store.insert_evidence(&evidence)?;
        Ok(evidence)
    }

    pub fn get_evidence(&self, evidence_id: &str) -> Result<Evidence, VerificationError> {
        let evidence = self.store.get_evidence(evidence_id)?;
        self.rehydrate_loaded_evidence(evidence)
    }

    pub fn list_task_evidence(&self, task_id: &str) -> Result<Vec<Evidence>, VerificationError> {
        let items = self.store.list_task_evidence(task_id)?;
        let mut restored = Vec::new();
        for item in items {
            match self.rehydrate_loaded_evidence(item.clone()) {
                Ok(evidence) => restored.push(evidence),
                Err(_) => {
                    let mut untrusted = item;
                    untrusted.provenance = EvidenceProvenance::Untrusted;
                    restored.push(untrusted);
                }
            }
        }
        Ok(restored)
    }

    pub fn audit_records(&self) -> Result<Vec<VerificationAuditRecord>, VerificationError> {
        self.store.audit_records()
    }

    pub fn verify(&mut self, request: &VerificationRequest) -> VerificationResult {
        let _ = self.audit(&request.task_id, "verification_started", "independent");
        if request.task_id.trim().is_empty() {
            let _ = self.audit(&request.task_id, "verification_error", "task_id boş");
            return VerificationResult::new(
                VerificationStatus::Error,
                "task_id boş olamaz",
                Vec::new(),
            );
        }

        let mut evidence = match self.list_task_evidence(&request.task_id) {
            Ok(items) => items,
            Err(error) => {
                let _ = self.audit(&request.task_id, "verification_error", &error.to_string());
                return VerificationResult::new(
                    VerificationStatus::Error,
                    error.to_string(),
                    Vec::new(),
                );
            }
        };

        if !request.evidence_ids.is_empty() {
            evidence.retain(|item| request.evidence_ids.contains(&item.evidence_id));
        }

        for item in &evidence {
            if item.task_id != request.task_id {
                let _ = self.audit(&request.task_id, "evidence_rejected", "yanlış task_id");
                return VerificationResult::new(
                    VerificationStatus::Failed,
                    "kanıt farklı göreve ait",
                    Vec::new(),
                );
            }
            if let Err(error) = self.ensure_integrity(item) {
                let _ = self.audit(&request.task_id, "hash_checked", "uyuşmazlık");
                let _ = self.audit(&request.task_id, "verification_failed", &error.to_string());
                return VerificationResult::new(
                    VerificationStatus::Failed,
                    error.to_string(),
                    Vec::new(),
                );
            }
            let _ = self.audit(&request.task_id, "hash_checked", "intact");
            if untrusted_source(&item.source) {
                let _ = self.audit(&request.task_id, "evidence_rejected", "sahte kaynak");
                return VerificationResult::new(
                    VerificationStatus::Failed,
                    "güvenilir olmayan kanıt kaynağı",
                    Vec::new(),
                );
            }
            match item.evidence_type {
                EvidenceType::File => {
                    if !item.provenance().is_trusted()
                        || !item.provenance_matches_collector()
                        || !trusted_collector(&item.collector_id)
                    {
                        let _ = self.audit(&request.task_id, "evidence_rejected", "sahte kaynak");
                        return VerificationResult::new(
                            VerificationStatus::Failed,
                            "güvenilir olmayan kanıt kaynağı",
                            Vec::new(),
                        );
                    }
                    if item.provenance() != EvidenceProvenance::FileCollector {
                        let _ = self.audit(
                            &request.task_id,
                            "evidence_rejected",
                            "canlı collector kökeni yok",
                        );
                        return VerificationResult::new(
                            VerificationStatus::Failed,
                            "doğrulanmamış collector kökeni",
                            Vec::new(),
                        );
                    }
                    if let Err(error) = self.revalidate_file_evidence(item) {
                        let _ =
                            self.audit(&request.task_id, "evidence_rejected", &error.to_string());
                        return VerificationResult::new(
                            VerificationStatus::Failed,
                            error.to_string(),
                            Vec::new(),
                        );
                    }
                }
                EvidenceType::CommandOutput
                | EvidenceType::BrowserSnapshot
                | EvidenceType::GuiState => {
                    // SQLite provenance güven üretmez. Canlı collector yokken kayıt Untrusted
                    // kalır ve ilgili kural NotImplemented üretebilir. Güven ileride yalnızca
                    // gerçek collector doğrulamasından kurulur.
                    if item.provenance().is_trusted()
                        || self.live_collection_supported(item.evidence_type)
                    {
                        let _ = self.audit(
                            &request.task_id,
                            "evidence_rejected",
                            "desteklenmeyen collector kökeni",
                        );
                        return VerificationResult::new(
                            VerificationStatus::Failed,
                            "doğrulanmamış collector kökeni",
                            Vec::new(),
                        );
                    }
                    let _ = self.audit(
                        &request.task_id,
                        "evidence_rejected",
                        "canlı collector yok; kayıt güvenilir sayılmadı",
                    );
                }
            }
        }

        if request.rules.is_empty() {
            let _ = self.audit(
                &request.task_id,
                "insufficient_evidence",
                "kural veya kanıt yok",
            );
            return VerificationResult::new(
                VerificationStatus::InsufficientEvidence,
                "doğrulama kuralı ve yeterli kanıt yok; model iddiası kanıt değildir",
                evidence
                    .iter()
                    .map(|item| item.evidence_id.clone())
                    .collect(),
            );
        }

        let mut evidence_ids = Vec::new();
        for rule in &request.rules {
            match self.evaluate_rule(&request.task_id, rule, &evidence) {
                Ok(ids) => evidence_ids.extend(ids),
                Err(result) => {
                    let event = match result.status {
                        VerificationStatus::Failed => "verification_failed",
                        VerificationStatus::InsufficientEvidence => "insufficient_evidence",
                        VerificationStatus::NotImplemented => "verification_not_implemented",
                        VerificationStatus::Error => "verification_error",
                        VerificationStatus::Verified => "verification_succeeded",
                    };
                    let _ = self.audit(&request.task_id, event, &result.reason);
                    return result;
                }
            }
        }

        let _ = self.audit(&request.task_id, "verification_succeeded", "verified");
        VerificationResult::new(
            VerificationStatus::Verified,
            "bağımsız kanıt kuralları sağlandı",
            evidence_ids,
        )
    }

    fn evaluate_rule(
        &mut self,
        task_id: &str,
        rule: &VerificationRule,
        evidence: &[Evidence],
    ) -> Result<Vec<String>, VerificationResult> {
        match rule {
            VerificationRule::FileHash {
                relative_path,
                expected_sha256,
                expected_content,
            } => self.evaluate_file_rule(
                task_id,
                relative_path,
                expected_sha256,
                expected_content,
                evidence,
            ),
            VerificationRule::CommandOutput {
                expected_exit_code,
                stdout_contains,
            } => self.evaluate_command_rule(
                task_id,
                *expected_exit_code,
                stdout_contains.as_deref(),
                evidence,
            ),
            VerificationRule::BrowserSnapshot { .. } => {
                if !self.browser_collector.live_collection_supported()
                    && !evidence.iter().any(|item| {
                        item.evidence_type == crate::types::EvidenceType::BrowserSnapshot
                    })
                {
                    Err(VerificationResult::new(
                        VerificationStatus::NotImplemented,
                        "browser kanıt toplayıcısı bu fazda canlı çalışmaz",
                        Vec::new(),
                    ))
                } else {
                    Err(VerificationResult::new(
                        VerificationStatus::NotImplemented,
                        "browser doğrulaması bu fazda uygulanmadı",
                        Vec::new(),
                    ))
                }
            }
            VerificationRule::GuiState { .. } => {
                let _ = self.gui_collector.live_collection_supported();
                Err(VerificationResult::new(
                    VerificationStatus::NotImplemented,
                    "GUI doğrulaması bu fazda uygulanmadı",
                    Vec::new(),
                ))
            }
        }
    }

    fn evaluate_file_rule(
        &mut self,
        task_id: &str,
        relative_path: &str,
        expected_sha256: &str,
        expected_content: &Option<String>,
        evidence: &[Evidence],
    ) -> Result<Vec<String>, VerificationResult> {
        let normalized = relative_path.replace('\\', "/");
        let source = format!("workspace/{normalized}");
        let related: Vec<&Evidence> = evidence
            .iter()
            .filter(|item| item.evidence_type == EvidenceType::File && item.source == source)
            .collect();
        let unique_hashes: HashSet<&str> = related
            .iter()
            .map(|item| item.content_hash.as_str())
            .collect();
        if unique_hashes.len() > 1 {
            return Err(VerificationResult::new(
                VerificationStatus::Failed,
                "çelişkili dosya kanıtları başarıya dönüşmez",
                related
                    .iter()
                    .map(|item| item.evidence_id.clone())
                    .collect(),
            ));
        }

        let live = match self.file_collector.collect(task_id, relative_path) {
            Ok(item) => item,
            Err(VerificationError::Invalid(message)) if message.contains("bulunamadı") => {
                return Err(VerificationResult::new(
                    VerificationStatus::Failed,
                    "dosya bulunamadı",
                    Vec::new(),
                ));
            }
            Err(VerificationError::Security(message)) => {
                return Err(VerificationResult::new(
                    VerificationStatus::Failed,
                    message,
                    Vec::new(),
                ));
            }
            Err(error) => {
                return Err(VerificationResult::new(
                    VerificationStatus::Error,
                    error.to_string(),
                    Vec::new(),
                ));
            }
        };

        if live.content_hash != expected_sha256 {
            return Err(VerificationResult::new(
                VerificationStatus::Failed,
                "dosya hash değeri beklenen ile uyuşmuyor",
                vec![live.evidence_id],
            ));
        }
        if let Some(expected) = expected_content {
            if live.content.as_deref() != Some(expected.as_str()) {
                return Err(VerificationResult::new(
                    VerificationStatus::Failed,
                    "dosya içeriği beklenen koşulu sağlamıyor",
                    vec![live.evidence_id],
                ));
            }
        }
        if let Some(stored) = related.first() {
            if stored.content_hash != live.content_hash {
                return Err(VerificationResult::new(
                    VerificationStatus::Failed,
                    "saklanan kanıt ile gözlenen dosya çelişiyor",
                    vec![stored.evidence_id.clone(), live.evidence_id],
                ));
            }
        }
        let live_id = live.evidence_id.clone();
        match self.ingest_evidence(live) {
            Ok(_) => {}
            Err(VerificationError::Rejected(message)) if message.contains("mükerrer") => {}
            Err(error) => {
                return Err(VerificationResult::new(
                    VerificationStatus::Error,
                    error.to_string(),
                    vec![live_id],
                ));
            }
        }
        let _ = self.audit(task_id, "evidence_collected", "file");
        Ok(related
            .iter()
            .map(|item| item.evidence_id.clone())
            .chain(std::iter::once(live_id))
            .collect())
    }

    fn evaluate_command_rule(
        &self,
        _task_id: &str,
        expected_exit_code: i32,
        stdout_contains: Option<&str>,
        evidence: &[Evidence],
    ) -> Result<Vec<String>, VerificationResult> {
        if !self.command_collector.live_collection_supported() {
            return Err(VerificationResult::new(
                VerificationStatus::NotImplemented,
                "canlı komut collector yok; kalıcı command provenance tek başına doğrulanamaz",
                Vec::new(),
            ));
        }
        let stored: Vec<&Evidence> = evidence
            .iter()
            .filter(|item| {
                item.evidence_type == crate::types::EvidenceType::CommandOutput
                    && item.provenance() == EvidenceProvenance::StoredCommandCollector
                    && item.provenance_matches_collector()
            })
            .collect();
        if stored.is_empty() {
            return Err(VerificationResult::new(
                VerificationStatus::NotImplemented,
                "canlı komut çalıştırma yok; doğrulanmış saklanmış komut kanıtı da yok",
                Vec::new(),
            ));
        }
        let mut ids = Vec::new();
        for item in stored {
            let payload: Value = serde_json::from_str(item.content.as_deref().unwrap_or(""))
                .map_err(|_| {
                    VerificationResult::new(
                        VerificationStatus::Failed,
                        "komut kanıtı bozuk",
                        vec![item.evidence_id.clone()],
                    )
                })?;
            let exit_code = payload
                .get("exit_code")
                .and_then(Value::as_i64)
                .ok_or_else(|| {
                    VerificationResult::new(
                        VerificationStatus::Failed,
                        "komut kanıtında exit_code yok",
                        vec![item.evidence_id.clone()],
                    )
                })?;
            if exit_code != i64::from(expected_exit_code) {
                return Err(VerificationResult::new(
                    VerificationStatus::Failed,
                    "komut çıkış kodu uyuşmuyor",
                    vec![item.evidence_id.clone()],
                ));
            }
            if let Some(needle) = stdout_contains {
                let stdout = payload.get("stdout").and_then(Value::as_str).unwrap_or("");
                if !stdout.contains(needle) {
                    return Err(VerificationResult::new(
                        VerificationStatus::Failed,
                        "komut çıktısı beklenen metni içermiyor",
                        vec![item.evidence_id.clone()],
                    ));
                }
            }
            ids.push(item.evidence_id.clone());
        }
        Ok(ids)
    }

    fn validate_evidence(&self, evidence: &Evidence) -> Result<(), VerificationError> {
        if evidence.task_id.trim().is_empty() {
            return Err(VerificationError::Invalid("task_id zorunludur".into()));
        }
        if !evidence.provenance().is_trusted()
            || !evidence.provenance_matches_collector()
            || !trusted_collector(&evidence.collector_id)
            || untrusted_source(&evidence.source)
        {
            return Err(VerificationError::Rejected(
                "sahte veya güvenilir olmayan kanıt kaynağı".into(),
            ));
        }
        if evidence.provenance() != EvidenceProvenance::FileCollector {
            return Err(VerificationError::Rejected(
                "doğrulanmamış collector kökeni kabul edilmez".into(),
            ));
        }
        if !evidence.has_payload() {
            return Err(VerificationError::Rejected("boş kanıt reddedildi".into()));
        }
        self.ensure_integrity(evidence)?;
        self.revalidate_file_evidence(evidence)?;
        Ok(())
    }

    fn rehydrate_loaded_evidence(
        &self,
        mut evidence: Evidence,
    ) -> Result<Evidence, VerificationError> {
        evidence.provenance = EvidenceProvenance::Untrusted;
        match evidence.evidence_type {
            EvidenceType::File => {
                self.ensure_integrity(&evidence)?;
                self.revalidate_file_evidence(&evidence)?;
                evidence.provenance = EvidenceProvenance::FileCollector;
                evidence.collector_id = "file-evidence-collector".into();
                Ok(evidence)
            }
            EvidenceType::CommandOutput
            | EvidenceType::BrowserSnapshot
            | EvidenceType::GuiState => Err(VerificationError::Rejected(
                "kalıcı kayıt collector yeniden doğrulaması olmadan güven kazanamaz".into(),
            )),
        }
    }

    fn revalidate_file_evidence(&self, evidence: &Evidence) -> Result<(), VerificationError> {
        if evidence.evidence_type != EvidenceType::File {
            return Err(VerificationError::Rejected(
                "dosya kökeni dosya kanıtı gerektirir".into(),
            ));
        }
        let relative = evidence
            .metadata
            .get("relative_path")
            .and_then(Value::as_str)
            .map(ToOwned::to_owned)
            .or_else(|| {
                evidence
                    .source
                    .strip_prefix("workspace/")
                    .map(ToOwned::to_owned)
            })
            .ok_or_else(|| VerificationError::Rejected("dosya kanıtında scope yolu yok".into()))?;
        let observed = self.file_collector.collect(&evidence.task_id, &relative)?;
        if observed.content_hash != evidence.content_hash {
            return Err(VerificationError::Rejected(
                "dosya kanıtı diskteki içerikle uyuşmuyor".into(),
            ));
        }
        Ok(())
    }

    fn payload_bytes(&self, evidence: &Evidence) -> Result<Vec<u8>, VerificationError> {
        if let Some(content) = &evidence.content {
            return Ok(content.as_bytes().to_vec());
        }
        if let Some(reference) = &evidence.content_ref {
            if evidence.evidence_type != EvidenceType::File {
                return Err(VerificationError::Invalid(
                    "yalnızca dosya kanıtı içerik referansı kullanabilir".into(),
                ));
            }
            let resolved = resolve_in_scope(self.file_collector.scope_root(), reference)?;
            return fs::read(&resolved).map_err(|err| VerificationError::Io(err.to_string()));
        }
        Err(VerificationError::Invalid(
            "kanıt içeriği veya güvenli referans eksik".into(),
        ))
    }

    fn ensure_integrity(&self, evidence: &Evidence) -> Result<(), VerificationError> {
        let bytes = self.payload_bytes(evidence)?;
        if sha256_hex(&bytes) != evidence.content_hash {
            return Err(VerificationError::Rejected(
                "kanıt hash bütünlüğü bozulmuş".into(),
            ));
        }
        if evidence.integrity_status == IntegrityStatus::Tampered {
            return Err(VerificationError::Rejected(
                "kanıt hash bütünlüğü bozulmuş".into(),
            ));
        }
        Ok(())
    }

    fn live_collection_supported(&self, evidence_type: EvidenceType) -> bool {
        match evidence_type {
            EvidenceType::File => self.file_collector.live_collection_supported(),
            EvidenceType::CommandOutput => self.command_collector.live_collection_supported(),
            EvidenceType::BrowserSnapshot => self.browser_collector.live_collection_supported(),
            EvidenceType::GuiState => self.gui_collector.live_collection_supported(),
        }
    }

    fn audit(&mut self, task_id: &str, event: &str, detail: &str) -> Result<(), VerificationError> {
        self.store
            .write_audit(&VerificationAuditRecord::new(task_id, event, detail))
    }

    pub fn file_scope(&self) -> PathBuf {
        self.file_collector.scope_root().to_path_buf()
    }
}

fn validate_sha256_hex(value: &str) -> Result<(), VerificationError> {
    let digest = value.trim();
    if digest.len() != 64 || !digest.chars().all(|ch| ch.is_ascii_hexdigit()) {
        return Err(VerificationError::Invalid(
            "SHA-256 değeri 64 hex karakter olmalıdır".into(),
        ));
    }
    Ok(())
}

pub trait Verifier {
    fn verify(
        &self,
        request: &VerificationRequest,
    ) -> Result<VerificationResult, VerificationError>;
}

pub struct UnimplementedVerifier;

impl Verifier for UnimplementedVerifier {
    fn verify(
        &self,
        _request: &VerificationRequest,
    ) -> Result<VerificationResult, VerificationError> {
        Err(VerificationError::NotImplemented)
    }
}
