use crate::audit::VerificationAuditRecord;
use crate::collectors::{
    resolve_in_scope, BrowserEvidenceCollector, CommandEvidenceCollector, FileEvidenceCollector,
    GuiEvidenceCollector,
};
use crate::error::VerificationError;
use crate::gui::{default_observer, observation_is_stale, GuiObserver};
use crate::hash::sha256_hex;
use crate::provenance::EvidenceProvenance;
use crate::store::EvidenceStore;
use crate::types::{
    trusted_collector, untrusted_source, Evidence, EvidenceType, IntegrityStatus,
    VerificationRequest, VerificationResult, VerificationRule, VerificationStatus,
};
use maraton_tools::{
    is_browser_observation_tool, normalize_browser_url, validate_stored_browser_url,
    BrowserReceiptBinding, CommandReceiptBinding, ExecutionAuditStore, SqliteExecutionAuditStore,
};
use serde_json::Value;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use uuid::Uuid;

pub struct VerificationEngine {
    store: EvidenceStore,
    file_collector: FileEvidenceCollector,
    command_collector: CommandEvidenceCollector,
    browser_collector: BrowserEvidenceCollector,
    gui_collector: GuiEvidenceCollector,
    gui_observer: Arc<dyn GuiObserver>,
    gui_collector_client: Option<crate::collector_ipc::GuiCollectorClient>,
    gui_portal_broker_client: Option<crate::portal_broker::GuiPortalBrokerClient>,
    gui_production: bool,
    gui_screenshot_byte_limit: usize,
    execution_root: PathBuf,
    #[cfg(any(test, feature = "test-support"))]
    allow_insecure_local_gui_storage: bool,
    #[cfg(any(test, feature = "test-support"))]
    allow_local_gui_helper: bool,
    #[cfg(any(test, feature = "test-support"))]
    fail_gui_collected_audit: bool,
    #[cfg(any(test, feature = "test-support"))]
    fail_gui_rollback: bool,
    #[cfg(any(test, feature = "test-support"))]
    forced_gui_observation_id: Option<String>,
    gui_orphans: Vec<String>,
}

impl VerificationEngine {
    pub fn open(root: &Path) -> Result<Self, VerificationError> {
        Self::open_with_file_scope(root, &root.join("workspace"))
    }

    pub fn open_production(root: &Path) -> Result<Self, VerificationError> {
        Self::open_production_with_file_scope(root, &root.join("workspace"))
    }

    pub fn open_production_with_file_scope(
        root: &Path,
        file_scope: &Path,
    ) -> Result<Self, VerificationError> {
        let mut engine = Self::open_with_file_scope(root, file_scope)?;
        let explicit_app = std::env::var_os(crate::gui_config::MARATON_APP_CONFIG_ENV)
            .filter(|raw| !raw.is_empty())
            .map(PathBuf::from);
        let local = root.join("config").join("maraton.toml");
        let app_path = if let Some(explicit) = explicit_app {
            Some(explicit)
        } else if local.is_file() {
            Some(local)
        } else {
            None
        };
        let runtime_path = crate::gui_config::default_gui_runtime_config_path();
        let config = crate::gui_config::load_gui_runtime_config_layers(
            app_path.as_deref(),
            runtime_path.as_deref(),
        )?;
        engine.apply_gui_runtime_config(&config)?;
        Ok(engine)
    }

    pub fn apply_gui_runtime_config(
        &mut self,
        config: &crate::gui_config::GuiRuntimeConfig,
    ) -> Result<(), VerificationError> {
        if let (Some(collector_uid), Some(broker_uid)) = (config.collector_uid, config.broker_uid) {
            if collector_uid == broker_uid {
                return Err(VerificationError::Security(
                    "GUI collector ve portal broker aynı UID olamaz".into(),
                ));
            }
        }
        self.gui_collector_client = config.collector_socket.as_ref().map(|socket| {
            crate::collector_ipc::GuiCollectorClient::new(socket.clone(), config.collector_uid)
        });
        self.gui_portal_broker_client = config.broker_socket.as_ref().map(|socket| {
            crate::portal_broker::GuiPortalBrokerClient::new(socket.clone(), config.broker_uid)
                .with_timeout(config.observation_timeout())
        });
        self.gui_production = true;
        self.gui_screenshot_byte_limit = config.screenshot_byte_limit;
        Ok(())
    }

    pub fn open_with_file_scope(root: &Path, file_scope: &Path) -> Result<Self, VerificationError> {
        std::fs::create_dir_all(file_scope)
            .map_err(|err| VerificationError::Storage(err.to_string()))?;
        let mut engine = Self {
            store: EvidenceStore::open(root)?,
            file_collector: FileEvidenceCollector::open(file_scope)?,
            command_collector: CommandEvidenceCollector,
            browser_collector: BrowserEvidenceCollector,
            gui_collector: GuiEvidenceCollector,
            gui_observer: default_observer(),
            gui_collector_client: crate::collector_ipc::GuiCollectorClient::from_env()?,
            gui_portal_broker_client: crate::portal_broker::GuiPortalBrokerClient::from_env()?,
            gui_production: false,
            gui_screenshot_byte_limit: crate::gui::GUI_SCREENSHOT_BYTE_LIMIT,
            execution_root: root.to_path_buf(),
            #[cfg(any(test, feature = "test-support"))]
            allow_insecure_local_gui_storage: false,
            #[cfg(any(test, feature = "test-support"))]
            allow_local_gui_helper: false,
            #[cfg(any(test, feature = "test-support"))]
            fail_gui_collected_audit: false,
            #[cfg(any(test, feature = "test-support"))]
            fail_gui_rollback: false,
            #[cfg(any(test, feature = "test-support"))]
            forced_gui_observation_id: None,
            gui_orphans: Vec::new(),
        };
        engine.refresh_gui_orphans()?;
        engine.audit_drop_cleanup_errors("gui-recovery")?;
        Ok(engine)
    }

    pub fn gui_orphan_observations(&self) -> &[String] {
        &self.gui_orphans
    }

    fn refresh_gui_orphans(&mut self) -> Result<(), VerificationError> {
        let scans = crate::gui::scan_gui_workspaces(&self.execution_root)?;
        let receipts = self.store.list_gui_receipt_ids()?;
        let screenshot_refs = self.store.list_gui_screenshot_refs()?;
        let mut orphans = Vec::new();
        let receipt_set: HashSet<&str> = receipts.iter().map(String::as_str).collect();
        for scan in &scans {
            if scan.unexpected || scan.has_transient_files || !scan.has_screenshot {
                orphans.push(scan.observation_id.clone());
                continue;
            }
            if !receipt_set.contains(scan.observation_id.as_str()) {
                orphans.push(scan.observation_id.clone());
            }
        }
        let remote_ids: HashSet<String> = if let Some(client) = &self.gui_collector_client {
            match client.list_observations() {
                Ok((ids, remote_orphans)) => {
                    for orphan in remote_orphans {
                        orphans.push(orphan);
                    }
                    ids.into_iter().collect()
                }
                Err(_) => HashSet::new(),
            }
        } else {
            HashSet::new()
        };
        for id in &remote_ids {
            if !receipt_set.contains(id.as_str()) {
                orphans.push(id.clone());
            }
        }
        for receipt in &receipts {
            let present = scans.iter().any(|scan| {
                scan.observation_id == *receipt && scan.has_screenshot && !scan.unexpected
            }) || remote_ids.contains(receipt);
            if !present {
                orphans.push(receipt.clone());
            }
        }
        for screenshot_ref in screenshot_refs {
            if let Some(id) =
                crate::collector_ipc::GuiCollectorClient::parse_collector_ref(&screenshot_ref)
            {
                if !remote_ids.contains(id) {
                    orphans.push(id.to_string());
                }
                continue;
            }
            let observation_id = screenshot_ref
                .strip_prefix("evidence/gui/")
                .and_then(|rest| rest.strip_suffix("/screenshot.png"));
            match observation_id {
                Some(id) if crate::gui::validate_observation_id(id).is_ok() => {
                    let present = scans
                        .iter()
                        .any(|scan| scan.observation_id == id && scan.has_screenshot);
                    if !present {
                        orphans.push(id.to_string());
                    }
                }
                _ => orphans.push(screenshot_ref),
            }
        }
        orphans.sort();
        orphans.dedup();
        self.gui_orphans = orphans;
        Ok(())
    }

    fn audit_drop_cleanup_errors(&mut self, task_id: &str) -> Result<(), VerificationError> {
        for detail in crate::gui::take_drop_cleanup_errors() {
            self.audit(task_id, "evidence_cleanup_failed", &detail)?;
        }
        Ok(())
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn open_with_gui_observer(
        root: &Path,
        observer: Arc<dyn GuiObserver>,
    ) -> Result<Self, VerificationError> {
        let mut engine = Self::open(root)?;
        engine.gui_observer = observer;
        Ok(engine)
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn fail_next_gui_collected_audit(&mut self) {
        self.fail_gui_collected_audit = true;
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn fail_next_gui_rollback(&mut self) {
        self.fail_gui_rollback = true;
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn force_gui_observation_id(&mut self, observation_id: impl Into<String>) {
        self.forced_gui_observation_id = Some(observation_id.into());
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn set_gui_collector_client(
        &mut self,
        client: Option<crate::collector_ipc::GuiCollectorClient>,
    ) {
        self.gui_collector_client = client;
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn set_gui_portal_broker_client(
        &mut self,
        client: Option<crate::portal_broker::GuiPortalBrokerClient>,
    ) {
        self.gui_portal_broker_client = client;
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn allow_insecure_local_gui_storage_for_tests(&mut self) {
        self.allow_insecure_local_gui_storage = true;
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn allow_local_gui_helper_for_tests(&mut self) {
        self.allow_local_gui_helper = true;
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

    pub fn collect_command(
        &mut self,
        receipt: &maraton_tools::CommandExecutionReceipt,
    ) -> Result<Evidence, VerificationError> {
        match self.command_collector.collect_from_receipt(receipt) {
            Ok(evidence) => {
                self.bind_command_receipt(receipt, &evidence)?;
                self.revalidate_command_evidence(&evidence)?;
                self.ingest_evidence(evidence.clone())?;
                self.audit(receipt.task_id(), "evidence_collected", "command")?;
                Ok(evidence)
            }
            Err(error) => {
                self.audit(receipt.task_id(), "evidence_rejected", &error.to_string())?;
                Err(error)
            }
        }
    }

    pub fn collect_browser(
        &mut self,
        receipt: &maraton_tools::BrowserExecutionReceipt,
    ) -> Result<Evidence, VerificationError> {
        match self.browser_collector.collect_from_receipt(receipt) {
            Ok(evidence) => {
                self.bind_browser_receipt(receipt, &evidence)?;
                self.revalidate_browser_evidence(&evidence)?;
                self.ingest_evidence(evidence.clone())?;
                self.audit(receipt.task_id(), "evidence_collected", "browser")?;
                Ok(evidence)
            }
            Err(error) => {
                self.audit(receipt.task_id(), "evidence_rejected", &error.to_string())?;
                Err(error)
            }
        }
    }

    pub fn collect_gui(&mut self, task_id: &str) -> Result<Evidence, VerificationError> {
        if task_id.trim().is_empty() {
            return Err(VerificationError::Invalid("task_id zorunludur".into()));
        }
        let observation_id = self.next_gui_observation_id()?;
        crate::gui::validate_observation_id(&observation_id)?;
        if let Some(client) = self.gui_collector_client.clone() {
            if self.gui_production && client.expected_uid().is_none() {
                let err = VerificationError::Security("GUI collector UID yapılandırılmamış".into());
                self.audit(task_id, "evidence_rejected", &err.to_string())?;
                return Err(err);
            }
            if self.gui_portal_broker_client.is_none()
                && !self.gui_production
                && !self.gui_observer.live_available()
            {
                let reason = if crate::gui::gui_session_available() {
                    "GUI collector kullanılamıyor"
                } else {
                    "GUI oturumu yok"
                };
                self.audit(task_id, "evidence_rejected", reason)?;
                return Err(VerificationError::NotImplemented);
            }
            return self.collect_gui_via_remote_collector(task_id, &observation_id, client);
        }
        if !self.gui_observer.live_available() {
            let reason = if crate::gui::gui_session_available() {
                "GUI collector kullanılamıyor"
            } else {
                "GUI oturumu yok"
            };
            self.audit(task_id, "evidence_rejected", reason)?;
            return Err(VerificationError::NotImplemented);
        }
        #[cfg(any(test, feature = "test-support"))]
        let allow_local = self.allow_insecure_local_gui_storage;
        #[cfg(not(any(test, feature = "test-support")))]
        let allow_local = false;
        if !allow_local {
            let err = VerificationError::Security(
                "ayrı UID GUI collector yapılandırılmamış; aynı UID yerel depolama reddedildi"
                    .into(),
            );
            self.audit(task_id, "evidence_rejected", &err.to_string())?;
            return Err(err);
        }
        let gui_dir = self.execution_root.join("evidence").join("gui");
        let mut workspace =
            match crate::gui::ObservationWorkspace::create(&gui_dir, &observation_id) {
                Ok(workspace) => workspace,
                Err(error) => {
                    self.audit(task_id, "evidence_rejected", &error.to_string())?;
                    return Err(error);
                }
            };
        let observation = match self.gui_observer.observe(workspace.path(), &observation_id) {
            Ok(observation) => observation,
            Err(error) => {
                self.cleanup_gui_workspace(task_id, &mut workspace)?;
                self.audit_gui_observe_error(task_id, &error)?;
                return Err(error);
            }
        };
        if observation.session_id_hash != self.gui_observer.session_binding() {
            self.cleanup_gui_workspace(task_id, &mut workspace)?;
            self.audit(task_id, "evidence_rejected", "GUI oturum bağı uyuşmuyor")?;
            return Err(VerificationError::Rejected(
                "GUI gözlemi mevcut oturuma ait değil".into(),
            ));
        }
        if let Err(error) = crate::gui::validate_observation(&observation) {
            self.cleanup_gui_workspace(task_id, &mut workspace)?;
            self.audit(task_id, "evidence_rejected", &error.to_string())?;
            return Err(error);
        }
        let mut screenshot = match workspace
            .create_private_file(crate::gui::GUI_SCREENSHOT_NAME, &observation.screenshot_png)
        {
            Ok(file) => file,
            Err(error) => {
                self.cleanup_gui_workspace(task_id, &mut workspace)?;
                self.audit(task_id, "evidence_rejected", &error.to_string())?;
                return Err(error);
            }
        };
        let screenshot_ref = crate::gui::ObservationWorkspace::screenshot_ref(&observation_id);
        let collected = self.gui_collector.collect_from_observation(
            task_id,
            &observation_id,
            &observation,
            &screenshot_ref,
        );
        let evidence = match collected {
            Ok(evidence) => evidence,
            Err(error) => {
                self.cleanup_gui_workspace(task_id, &mut workspace)?;
                self.audit(task_id, "evidence_rejected", &error.to_string())?;
                return Err(error);
            }
        };
        if let Err(error) = self.store.insert_gui_receipt(
            &observation_id,
            task_id,
            &evidence.content_hash,
            &sha256_hex(&observation.screenshot_png),
            &observation.session_id_hash,
            &observation.collected_at,
        ) {
            self.cleanup_gui_workspace(task_id, &mut workspace)?;
            self.audit(task_id, "evidence_rejected", &error.to_string())?;
            return Err(error);
        }
        if let Err(error) = self.revalidate_gui_evidence(&evidence) {
            self.rollback_gui_collection(
                task_id,
                &observation_id,
                &evidence.evidence_id,
                &mut workspace,
            )?;
            self.audit(task_id, "evidence_rejected", &error.to_string())?;
            return Err(error);
        }
        if let Err(error) = self.ingest_evidence(evidence.clone()) {
            self.rollback_gui_collection(
                task_id,
                &observation_id,
                &evidence.evidence_id,
                &mut workspace,
            )?;
            self.audit(task_id, "evidence_rejected", &error.to_string())?;
            return Err(error);
        }
        if let Err(error) = self.write_gui_collected_audit(task_id) {
            self.rollback_gui_collection(
                task_id,
                &observation_id,
                &evidence.evidence_id,
                &mut workspace,
            )?;
            self.audit(task_id, "evidence_rejected", &error.to_string())?;
            return Err(error);
        }
        screenshot.disarm();
        workspace.keep();
        self.refresh_gui_orphans()?;
        self.audit_drop_cleanup_errors(task_id)?;
        Ok(evidence)
    }

    fn collect_gui_via_remote_collector(
        &mut self,
        task_id: &str,
        observation_id: &str,
        client: crate::collector_ipc::GuiCollectorClient,
    ) -> Result<Evidence, VerificationError> {
        if self.gui_production && client.expected_uid().is_none() {
            let err = VerificationError::Security("GUI collector UID yapılandırılmamış".into());
            self.audit(task_id, "evidence_rejected", &err.to_string())?;
            return Err(err);
        }
        let (observation, expected_session) = if let Some(broker) =
            self.gui_portal_broker_client.clone()
        {
            if self.gui_production && broker.expected_uid().is_none() {
                let err =
                    VerificationError::Security("GUI portal broker UID yapılandırılmamış".into());
                self.audit(task_id, "evidence_rejected", &err.to_string())?;
                return Err(err);
            }
            let health = match broker.health() {
                Ok(health) => health,
                Err(error) => {
                    self.audit_gui_observe_error(task_id, &error)?;
                    return Err(error);
                }
            };
            if self.gui_production && !health.session_available {
                let err = VerificationError::NotImplemented;
                self.audit(task_id, "evidence_rejected", "GUI oturumu yok")?;
                return Err(err);
            }
            if !is_valid_session_hash(&health.session_id_hash) {
                let err = VerificationError::Rejected(
                    "GUI portal broker oturum kimliği geçersiz veya eksik".into(),
                );
                self.audit(task_id, "evidence_rejected", &err.to_string())?;
                return Err(err);
            }
            let observation = match broker.capture_observation(observation_id) {
                Ok(observation) => observation,
                Err(error) => {
                    self.audit_gui_observe_error(task_id, &error)?;
                    return Err(error);
                }
            };
            (observation, health.session_id_hash)
        } else {
            #[cfg(any(test, feature = "test-support"))]
            let allow_helper = self.allow_local_gui_helper;
            #[cfg(not(any(test, feature = "test-support")))]
            let allow_helper = false;
            if self.gui_production || !allow_helper {
                let err = VerificationError::Security(
                    "GUI portal broker yapılandırılmamış; yerel helper fallback reddedildi".into(),
                );
                self.audit(task_id, "evidence_rejected", &err.to_string())?;
                return Err(err);
            }
            let gui_dir = self.execution_root.join("evidence").join("gui");
            let mut workspace =
                match crate::gui::ObservationWorkspace::create(&gui_dir, observation_id) {
                    Ok(workspace) => workspace,
                    Err(error) => {
                        self.audit(task_id, "evidence_rejected", &error.to_string())?;
                        return Err(error);
                    }
                };
            let observation = match self.gui_observer.observe(workspace.path(), observation_id) {
                Ok(observation) => observation,
                Err(error) => {
                    self.cleanup_gui_workspace(task_id, &mut workspace)?;
                    self.audit_gui_observe_error(task_id, &error)?;
                    return Err(error);
                }
            };
            // Transient local workspace is cleaned up immediately once bytes are received;
            // persistent screenshot lives exclusively in the separate-UID collector daemon.
            self.cleanup_gui_workspace(task_id, &mut workspace)?;
            (observation, self.gui_observer.session_binding())
        };
        if observation.screenshot_png.len() > self.gui_screenshot_byte_limit {
            let err = VerificationError::Rejected("GUI screenshot boyut sınırını aşıyor".into());
            self.audit(task_id, "evidence_rejected", &err.to_string())?;
            return Err(err);
        }
        if !is_valid_session_hash(&expected_session)
            || observation.session_id_hash != expected_session
        {
            self.audit(task_id, "evidence_rejected", "GUI oturum bağı uyuşmuyor")?;
            return Err(VerificationError::Rejected(
                "GUI gözlemi mevcut broker oturumuna ait değil".into(),
            ));
        }
        if let Err(error) = crate::gui::validate_observation(&observation) {
            self.audit(task_id, "evidence_rejected", &error.to_string())?;
            return Err(error);
        }
        let stored = match client.store_observation(
            observation_id,
            task_id,
            &observation.session_id_hash,
            &observation.collected_at,
            &observation.screenshot_png,
        ) {
            Ok(stored) => stored,
            Err(error) => {
                self.audit(task_id, "evidence_rejected", &error.to_string())?;
                return Err(error);
            }
        };
        let collected = self.gui_collector.collect_from_observation(
            task_id,
            observation_id,
            &observation,
            &stored.storage_ref,
        );
        let evidence = match collected {
            Ok(evidence) => evidence,
            Err(error) => {
                let _ = client.delete_observation(observation_id);
                self.audit(task_id, "evidence_rejected", &error.to_string())?;
                return Err(error);
            }
        };
        if let Err(error) = self.store.insert_gui_receipt(
            observation_id,
            task_id,
            &evidence.content_hash,
            &stored.screenshot_sha256,
            &observation.session_id_hash,
            &observation.collected_at,
        ) {
            if let Err(cleanup_error) = client.delete_observation(observation_id) {
                self.audit(
                    task_id,
                    "evidence_cleanup_failed",
                    &cleanup_error.to_string(),
                )?;
                return Err(VerificationError::Io(format!(
                    "{error}; collector cleanup başarısız: {cleanup_error}"
                )));
            }
            self.audit(task_id, "evidence_rejected", &error.to_string())?;
            return Err(error);
        }
        if let Err(error) = self.revalidate_gui_evidence(&evidence) {
            self.rollback_remote_gui_collection(
                task_id,
                observation_id,
                &evidence.evidence_id,
                &client,
            )?;
            self.audit(task_id, "evidence_rejected", &error.to_string())?;
            return Err(error);
        }
        if let Err(error) = self.ingest_evidence(evidence.clone()) {
            self.rollback_remote_gui_collection(
                task_id,
                observation_id,
                &evidence.evidence_id,
                &client,
            )?;
            self.audit(task_id, "evidence_rejected", &error.to_string())?;
            return Err(error);
        }
        if let Err(error) = self.write_gui_collected_audit(task_id) {
            self.rollback_remote_gui_collection(
                task_id,
                observation_id,
                &evidence.evidence_id,
                &client,
            )?;
            self.audit(task_id, "evidence_rejected", &error.to_string())?;
            return Err(error);
        }
        self.refresh_gui_orphans()?;
        self.audit_drop_cleanup_errors(task_id)?;
        Ok(evidence)
    }

    fn rollback_remote_gui_collection(
        &mut self,
        task_id: &str,
        observation_id: &str,
        evidence_id: &str,
        client: &crate::collector_ipc::GuiCollectorClient,
    ) -> Result<(), VerificationError> {
        let mut rollback_error = None;
        #[cfg(any(test, feature = "test-support"))]
        if self.fail_gui_rollback {
            self.fail_gui_rollback = false;
            rollback_error = Some(VerificationError::Storage("GUI rollback başarısız".into()));
        } else if let Err(error) =
            self.store
                .rollback_gui_observation(task_id, observation_id, evidence_id)
        {
            rollback_error = Some(error);
        }
        #[cfg(not(any(test, feature = "test-support")))]
        if let Err(error) =
            self.store
                .rollback_gui_observation(task_id, observation_id, evidence_id)
        {
            rollback_error = Some(error);
        }
        if let Err(cleanup_error) = client.delete_observation(observation_id) {
            self.audit(
                task_id,
                "evidence_cleanup_failed",
                &cleanup_error.to_string(),
            )?;
            rollback_error = Some(match rollback_error {
                Some(error) => VerificationError::Storage(format!(
                    "{error}; collector cleanup başarısız: {cleanup_error}"
                )),
                None => cleanup_error,
            });
        }
        let _ = self.refresh_gui_orphans();
        if let Some(error) = rollback_error {
            if let Err(audit_error) =
                self.audit(task_id, "evidence_rollback_failed", &error.to_string())
            {
                return Err(VerificationError::Storage(format!(
                    "{error}; rollback audit yazılamadı: {audit_error}"
                )));
            }
            return Err(error);
        }
        Ok(())
    }

    fn audit_gui_observe_error(
        &mut self,
        task_id: &str,
        error: &VerificationError,
    ) -> Result<(), VerificationError> {
        let detail = error.to_string();
        if detail.contains("temizlenemedi") {
            self.audit(task_id, "evidence_cleanup_failed", &detail)?;
        }
        self.audit(task_id, "evidence_rejected", &detail)
    }

    fn cleanup_gui_workspace(
        &mut self,
        task_id: &str,
        workspace: &mut crate::gui::ObservationWorkspace,
    ) -> Result<(), VerificationError> {
        let cleanup = workspace.cleanup_all();
        self.audit_drop_cleanup_errors(task_id)?;
        self.refresh_gui_orphans()?;
        if let Err(error) = cleanup {
            self.audit(task_id, "evidence_cleanup_failed", &error.to_string())?;
            return Err(error);
        }
        Ok(())
    }

    fn next_gui_observation_id(&mut self) -> Result<String, VerificationError> {
        #[cfg(any(test, feature = "test-support"))]
        if let Some(forced) = self.forced_gui_observation_id.take() {
            crate::gui::validate_observation_id(&forced)?;
            return Ok(forced);
        }
        Ok(format!("gui-{}", Uuid::new_v4().simple()))
    }

    fn write_gui_collected_audit(&mut self, task_id: &str) -> Result<(), VerificationError> {
        #[cfg(any(test, feature = "test-support"))]
        if self.fail_gui_collected_audit {
            self.fail_gui_collected_audit = false;
            return Err(VerificationError::Storage(
                "GUI evidence_collected audit yazılamadı".into(),
            ));
        }
        self.audit(task_id, "evidence_collected", "gui")
    }

    fn rollback_gui_collection(
        &mut self,
        task_id: &str,
        observation_id: &str,
        evidence_id: &str,
        workspace: &mut crate::gui::ObservationWorkspace,
    ) -> Result<(), VerificationError> {
        let mut rollback_error = None;
        #[cfg(any(test, feature = "test-support"))]
        if self.fail_gui_rollback {
            self.fail_gui_rollback = false;
            rollback_error = Some(VerificationError::Storage("GUI rollback başarısız".into()));
        } else if let Err(error) =
            self.store
                .rollback_gui_observation(task_id, observation_id, evidence_id)
        {
            rollback_error = Some(error);
        }
        #[cfg(not(any(test, feature = "test-support")))]
        if let Err(error) =
            self.store
                .rollback_gui_observation(task_id, observation_id, evidence_id)
        {
            rollback_error = Some(error);
        }
        let cleanup_result = workspace.cleanup_all();
        self.audit_drop_cleanup_errors(task_id)?;
        self.refresh_gui_orphans()?;
        if let Err(cleanup_error) = cleanup_result {
            self.audit(
                task_id,
                "evidence_cleanup_failed",
                &cleanup_error.to_string(),
            )?;
            rollback_error = Some(match rollback_error {
                Some(error) => VerificationError::Storage(format!(
                    "{error}; GUI cleanup başarısız: {cleanup_error}"
                )),
                None => cleanup_error,
            });
        }
        if let Some(error) = rollback_error {
            if let Err(audit_error) =
                self.audit(task_id, "evidence_rollback_failed", &error.to_string())
            {
                return Err(VerificationError::Storage(format!(
                    "{error}; rollback audit yazılamadı: {audit_error}"
                )));
            }
            return Err(error);
        }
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
        if let Err(error) = self.audit(&request.task_id, "verification_started", "independent") {
            return VerificationResult::new(
                VerificationStatus::Error,
                format!("doğrulama audit yazılamadı: {error}"),
                Vec::new(),
            );
        }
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
                EvidenceType::CommandOutput => {
                    if item.provenance() == EvidenceProvenance::CommandCollector
                        && item.provenance_matches_collector()
                        && trusted_collector(&item.collector_id)
                    {
                        if let Err(error) = self.revalidate_command_evidence(item) {
                            let _ = self.audit(
                                &request.task_id,
                                "evidence_rejected",
                                &error.to_string(),
                            );
                            return VerificationResult::new(
                                VerificationStatus::Failed,
                                error.to_string(),
                                Vec::new(),
                            );
                        }
                    } else {
                        let _ = self.audit(
                            &request.task_id,
                            "evidence_rejected",
                            "canlı collector doğrulaması yok; kayıt güvenilir sayılmadı",
                        );
                    }
                }
                EvidenceType::BrowserSnapshot => {
                    if item.provenance() == EvidenceProvenance::BrowserCollector
                        && item.provenance_matches_collector()
                        && trusted_collector(&item.collector_id)
                    {
                        if let Err(error) = self.revalidate_browser_evidence(item) {
                            let _ = self.audit(
                                &request.task_id,
                                "evidence_rejected",
                                &error.to_string(),
                            );
                            return VerificationResult::new(
                                VerificationStatus::Failed,
                                error.to_string(),
                                Vec::new(),
                            );
                        }
                    } else {
                        let _ = self.audit(
                            &request.task_id,
                            "evidence_rejected",
                            "canlı collector doğrulaması yok; kayıt güvenilir sayılmadı",
                        );
                    }
                }
                EvidenceType::GuiState => {
                    if item.provenance() == EvidenceProvenance::GuiCollector
                        && item.provenance_matches_collector()
                        && trusted_collector(&item.collector_id)
                    {
                        if let Err(error) = self.revalidate_gui_evidence(item) {
                            let _ = self.audit(
                                &request.task_id,
                                "evidence_rejected",
                                &error.to_string(),
                            );
                            return VerificationResult::new(
                                VerificationStatus::Failed,
                                error.to_string(),
                                Vec::new(),
                            );
                        }
                    } else {
                        let _ = self.audit(
                            &request.task_id,
                            "evidence_rejected",
                            "canlı GUI collector doğrulaması yok; kayıt güvenilir sayılmadı",
                        );
                        return VerificationResult::new(
                            VerificationStatus::Failed,
                            "doğrulanmamış GUI collector kökeni",
                            Vec::new(),
                        );
                    }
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

        if let Err(error) = self.audit(&request.task_id, "verification_succeeded", "verified") {
            return VerificationResult::new(
                VerificationStatus::Error,
                format!("doğrulama audit yazılamadı: {error}"),
                Vec::new(),
            );
        }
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
            VerificationRule::BrowserSnapshot { expected_url } => {
                self.evaluate_browser_rule(task_id, expected_url, evidence)
            }
            VerificationRule::GuiState { expected_window } => {
                self.evaluate_gui_rule(task_id, expected_window, evidence)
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
        let related: Vec<&Evidence> = evidence
            .iter()
            .filter(|item| {
                item.evidence_type == EvidenceType::File
                    && crate::collectors::evidence_relative_path(item).as_deref()
                        == Some(normalized.as_str())
            })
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
        task_id: &str,
        expected_exit_code: i32,
        stdout_contains: Option<&str>,
        evidence: &[Evidence],
    ) -> Result<Vec<String>, VerificationResult> {
        let trusted: Vec<&Evidence> = evidence
            .iter()
            .filter(|item| {
                item.evidence_type == crate::types::EvidenceType::CommandOutput
                    && item.task_id == task_id
                    && item.provenance() == EvidenceProvenance::CommandCollector
                    && item.provenance_matches_collector()
            })
            .collect();
        if trusted.is_empty() {
            return Err(VerificationResult::new(
                VerificationStatus::NotImplemented,
                "canlı komut çalıştırma yok; doğrulanmış komut kanıtı da yok",
                Vec::new(),
            ));
        }
        let mut matched = Vec::new();
        let mut last_failure = None;
        for item in &trusted {
            if let Err(error) = self.revalidate_command_evidence(item) {
                return Err(VerificationResult::new(
                    VerificationStatus::Failed,
                    error.to_string(),
                    vec![item.evidence_id.clone()],
                ));
            }
            let payload: Value = serde_json::from_str(item.content.as_deref().unwrap_or(""))
                .map_err(|_| {
                    VerificationResult::new(
                        VerificationStatus::Failed,
                        "komut kanıtı bozuk",
                        vec![item.evidence_id.clone()],
                    )
                })?;
            if payload.get("task_id").and_then(Value::as_str) != Some(task_id) {
                return Err(VerificationResult::new(
                    VerificationStatus::Failed,
                    "kanıt farklı göreve ait",
                    vec![item.evidence_id.clone()],
                ));
            }
            let execution_id = payload
                .get("execution_id")
                .and_then(Value::as_str)
                .unwrap_or("");
            if execution_id.is_empty() {
                return Err(VerificationResult::new(
                    VerificationStatus::Failed,
                    "komut kanıtında execution_id yok",
                    vec![item.evidence_id.clone()],
                ));
            }
            let timed_out = payload
                .get("timed_out")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let cancelled = payload
                .get("cancelled")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let termination = payload
                .get("termination")
                .and_then(Value::as_str)
                .unwrap_or("");
            let execution_status = payload
                .get("execution_status")
                .and_then(Value::as_str)
                .unwrap_or("");
            if timed_out
                || cancelled
                || termination == "uncertain"
                || execution_status != "succeeded"
            {
                last_failure = Some(VerificationResult::new(
                    VerificationStatus::Failed,
                    if timed_out {
                        "zaman aşımına uğrayan komut doğrulanmış başarı üretmez"
                    } else if cancelled {
                        "iptal edilen komut doğrulanmış başarı üretmez"
                    } else if termination == "uncertain" {
                        "belirsiz sonlanan komut doğrulanmış başarı üretmez"
                    } else {
                        "başarısız yürütme doğrulanmış başarı üretmez"
                    },
                    vec![item.evidence_id.clone()],
                ));
                continue;
            }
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
                last_failure = Some(VerificationResult::new(
                    VerificationStatus::Failed,
                    "komut çıkış kodu uyuşmuyor",
                    vec![item.evidence_id.clone()],
                ));
                continue;
            }
            if let Some(needle) = stdout_contains {
                let stdout_truncated = payload
                    .get("stdout_truncated")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                let output_complete = payload
                    .get("output_complete")
                    .and_then(Value::as_bool)
                    .unwrap_or(!stdout_truncated);
                if stdout_truncated || !output_complete {
                    last_failure = Some(VerificationResult::new(
                        VerificationStatus::Failed,
                        "kesilmiş komut çıktısı tam çıktı olarak doğrulanamaz",
                        vec![item.evidence_id.clone()],
                    ));
                    continue;
                }
                let stdout = payload.get("stdout").and_then(Value::as_str).unwrap_or("");
                if !stdout.contains(needle) {
                    last_failure = Some(VerificationResult::new(
                        VerificationStatus::Failed,
                        "komut çıktısı beklenen metni içermiyor",
                        vec![item.evidence_id.clone()],
                    ));
                    continue;
                }
            }
            matched.push(item.evidence_id.clone());
        }
        if matched.is_empty() {
            return Err(last_failure.unwrap_or_else(|| {
                VerificationResult::new(
                    VerificationStatus::Failed,
                    "komut kanıtı kuralı sağlamadı",
                    trusted
                        .iter()
                        .map(|item| item.evidence_id.clone())
                        .collect(),
                )
            }));
        }
        Ok(matched)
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
        match evidence.provenance() {
            EvidenceProvenance::FileCollector => {
                if !evidence.has_payload() {
                    return Err(VerificationError::Rejected("boş kanıt reddedildi".into()));
                }
                self.ensure_integrity(evidence)?;
                self.revalidate_file_evidence(evidence)?;
            }
            EvidenceProvenance::CommandCollector => {
                if !evidence.has_payload() {
                    return Err(VerificationError::Rejected("boş kanıt reddedildi".into()));
                }
                self.ensure_integrity(evidence)?;
                self.revalidate_command_evidence(evidence)?;
            }
            EvidenceProvenance::BrowserCollector => {
                if !evidence.has_payload() {
                    return Err(VerificationError::Rejected("boş kanıt reddedildi".into()));
                }
                self.ensure_integrity(evidence)?;
                self.revalidate_browser_evidence(evidence)?;
            }
            EvidenceProvenance::GuiCollector => {
                if !evidence.has_payload() {
                    return Err(VerificationError::Rejected("boş kanıt reddedildi".into()));
                }
                self.ensure_integrity(evidence)?;
                self.revalidate_gui_evidence(evidence)?;
            }
            _ => {
                return Err(VerificationError::Rejected(
                    "doğrulanmamış collector kökeni kabul edilmez".into(),
                ));
            }
        }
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
            EvidenceType::CommandOutput => {
                self.ensure_integrity(&evidence)?;
                self.revalidate_command_evidence(&evidence)?;
                evidence.provenance = EvidenceProvenance::CommandCollector;
                evidence.collector_id = "command-evidence-collector".into();
                Ok(evidence)
            }
            EvidenceType::BrowserSnapshot => {
                self.ensure_integrity(&evidence)?;
                self.revalidate_browser_evidence(&evidence)?;
                evidence.provenance = EvidenceProvenance::BrowserCollector;
                evidence.collector_id = "browser-evidence-collector".into();
                Ok(evidence)
            }
            EvidenceType::GuiState => {
                self.ensure_integrity(&evidence)?;
                self.revalidate_gui_evidence(&evidence)?;
                evidence.provenance = EvidenceProvenance::GuiCollector;
                evidence.collector_id = "gui-evidence-collector".into();
                Ok(evidence)
            }
        }
    }

    fn revalidate_command_evidence(&self, evidence: &Evidence) -> Result<(), VerificationError> {
        if evidence.evidence_type != EvidenceType::CommandOutput {
            return Err(VerificationError::Rejected(
                "komut kökeni komut kanıtı gerektirir".into(),
            ));
        }
        if evidence.collector_id != "command-evidence-collector"
            && evidence.collector_id != "stored-command-evidence"
        {
            return Err(VerificationError::Rejected(
                "komut collector kimliği geçersiz".into(),
            ));
        }
        if evidence.collector_id == "stored-command-evidence" {
            return Err(VerificationError::Rejected(
                "saklanmış komut çıktısı canlı collector olmadan güven kazanamaz".into(),
            ));
        }
        let payload: Value = serde_json::from_str(evidence.content.as_deref().unwrap_or(""))
            .map_err(|_| VerificationError::Rejected("komut kanıtı bozuk".into()))?;
        let execution_id = payload
            .get("execution_id")
            .and_then(Value::as_str)
            .ok_or_else(|| VerificationError::Rejected("execution_id yok".into()))?;
        let payload_task = payload.get("task_id").and_then(Value::as_str).unwrap_or("");
        if payload_task != evidence.task_id {
            return Err(VerificationError::Rejected(
                "komut kanıtı task_id uyuşmuyor".into(),
            ));
        }
        let argv_hash = payload
            .get("argv_hash")
            .and_then(Value::as_str)
            .unwrap_or("");
        if argv_hash.len() != 64 || !argv_hash.chars().all(|ch| ch.is_ascii_hexdigit()) {
            return Err(VerificationError::Rejected(
                "komut kanıtında argv hash yok".into(),
            ));
        }
        let started_at = payload
            .get("started_at")
            .and_then(Value::as_str)
            .unwrap_or("");
        let finished_at = payload
            .get("finished_at")
            .and_then(Value::as_str)
            .unwrap_or("");
        if started_at.is_empty() || finished_at.is_empty() {
            return Err(VerificationError::Rejected(
                "komut kanıtında başlangıç veya bitiş zamanı yok".into(),
            ));
        }
        let stdout = payload.get("stdout").and_then(Value::as_str).unwrap_or("");
        let stderr = payload.get("stderr").and_then(Value::as_str).unwrap_or("");
        if payload.get("stdout_hash").and_then(Value::as_str)
            != Some(sha256_hex(stdout.as_bytes()).as_str())
            || payload.get("stderr_hash").and_then(Value::as_str)
                != Some(sha256_hex(stderr.as_bytes()).as_str())
        {
            return Err(VerificationError::Rejected(
                "komut çıktı hash değeri uyuşmuyor".into(),
            ));
        }
        let payload_status = payload
            .get("execution_status")
            .and_then(Value::as_str)
            .unwrap_or("");
        let payload_tool = payload.get("tool_id").and_then(Value::as_str).unwrap_or("");
        if payload_tool != "terminal.run" {
            return Err(VerificationError::Rejected(
                "komut kanıtı tool_id uyuşmuyor".into(),
            ));
        }
        let content = evidence.content.as_deref().unwrap_or("");
        let payload_digest = sha256_hex(content.as_bytes());
        if payload_digest != evidence.content_hash {
            return Err(VerificationError::Rejected(
                "kanıt hash bütünlüğü bozulmuş".into(),
            ));
        }
        let store = SqliteExecutionAuditStore::open(&self.execution_root)
            .map_err(|err| VerificationError::Storage(err.0))?;
        let binding = store
            .command_receipt(execution_id)
            .map_err(|err| VerificationError::Storage(err.0))?
            .ok_or_else(|| {
                VerificationError::Rejected(
                    "execution audit kaydında komut payload bağı yok".into(),
                )
            })?;
        if binding.payload_sha256 != payload_digest
            || binding.task_id != evidence.task_id
            || binding.tool_id != "terminal.run"
            || !binding.handler_invoked
            || binding.execution_status != payload_status
        {
            return Err(VerificationError::Rejected(
                "komut payload özeti execution audit bağıyla uyuşmuyor".into(),
            ));
        }
        let records = store
            .records()
            .map_err(|err| VerificationError::Storage(err.0))?;
        let matched = records.iter().any(|record| {
            record.execution_id == execution_id
                && record.task_id == evidence.task_id
                && record.tool_id == "terminal.run"
                && record.handler_invoked
                && record.execution_status == payload_status
                && record.idempotency_result != "replayed"
        });
        if !matched {
            return Err(VerificationError::Rejected(
                "execution audit kaydı komut kanıtıyla eşleşmiyor".into(),
            ));
        }
        Ok(())
    }

    fn bind_command_receipt(
        &self,
        receipt: &maraton_tools::CommandExecutionReceipt,
        evidence: &Evidence,
    ) -> Result<(), VerificationError> {
        let content = evidence
            .content
            .as_deref()
            .ok_or_else(|| VerificationError::Rejected("komut kanıtı içeriği yok".into()))?;
        let mut store = SqliteExecutionAuditStore::open(&self.execution_root)
            .map_err(|err| VerificationError::Storage(err.0))?;
        let records = store
            .records()
            .map_err(|err| VerificationError::Storage(err.0))?;
        let matched = records.iter().any(|record| {
            record.execution_id == receipt.execution_id()
                && record.task_id == receipt.task_id()
                && record.tool_id == "terminal.run"
                && record.handler_invoked
                && record.execution_status == receipt.execution_status()
                && record.idempotency_result != "replayed"
        });
        if !matched {
            return Err(VerificationError::Rejected(
                "execution audit kaydı olmadan komut payload bağı kurulamaz".into(),
            ));
        }
        store
            .bind_command_receipt(&CommandReceiptBinding {
                execution_id: receipt.execution_id().to_string(),
                task_id: receipt.task_id().to_string(),
                tool_id: receipt.tool_id().to_string(),
                payload_sha256: sha256_hex(content.as_bytes()),
                execution_status: receipt.execution_status().to_string(),
                handler_invoked: receipt.handler_invoked(),
            })
            .map_err(|err| VerificationError::Rejected(err.0))?;
        Ok(())
    }

    fn evaluate_browser_rule(
        &self,
        task_id: &str,
        expected_url: &str,
        evidence: &[Evidence],
    ) -> Result<Vec<String>, VerificationResult> {
        let trusted: Vec<&Evidence> = evidence
            .iter()
            .filter(|item| {
                item.evidence_type == EvidenceType::BrowserSnapshot
                    && item.task_id == task_id
                    && item.provenance() == EvidenceProvenance::BrowserCollector
                    && item.provenance_matches_collector()
            })
            .collect();
        if trusted.is_empty() {
            return Err(VerificationResult::new(
                VerificationStatus::NotImplemented,
                "browser çalıştırılmadı; doğrulanmış sayfa kanıtı yok",
                Vec::new(),
            ));
        }
        if expected_url.trim().is_empty() {
            return Err(VerificationResult::new(
                VerificationStatus::Failed,
                "beklenen URL boş olamaz",
                Vec::new(),
            ));
        }
        let expected = normalize_browser_url(expected_url);
        let mut matched = Vec::new();
        let mut last_failure = None;
        for item in &trusted {
            if let Err(error) = self.revalidate_browser_evidence(item) {
                return Err(VerificationResult::new(
                    VerificationStatus::Failed,
                    error.to_string(),
                    vec![item.evidence_id.clone()],
                ));
            }
            let payload: Value = serde_json::from_str(item.content.as_deref().unwrap_or(""))
                .map_err(|_| {
                    VerificationResult::new(
                        VerificationStatus::Failed,
                        "browser kanıtı bozuk",
                        vec![item.evidence_id.clone()],
                    )
                })?;
            if payload.get("task_id").and_then(Value::as_str) != Some(task_id) {
                return Err(VerificationResult::new(
                    VerificationStatus::Failed,
                    "kanıt farklı göreve ait",
                    vec![item.evidence_id.clone()],
                ));
            }
            let timed_out = payload
                .get("timed_out")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let cancelled = payload
                .get("cancelled")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let execution_status = payload
                .get("execution_status")
                .and_then(Value::as_str)
                .unwrap_or("");
            if timed_out || cancelled || execution_status != "succeeded" {
                last_failure = Some(VerificationResult::new(
                    VerificationStatus::Failed,
                    if timed_out {
                        "zaman aşımına uğrayan browser gözlemi doğrulanmış başarı üretmez"
                    } else if cancelled {
                        "iptal edilen browser gözlemi doğrulanmış başarı üretmez"
                    } else {
                        "başarısız browser yürütmesi doğrulanmış başarı üretmez"
                    },
                    vec![item.evidence_id.clone()],
                ));
                continue;
            }
            let observed = payload.get("url").and_then(Value::as_str).unwrap_or("");
            if observed.trim().is_empty() {
                return Err(VerificationResult::new(
                    VerificationStatus::Failed,
                    "browser kanıtında URL yok",
                    vec![item.evidence_id.clone()],
                ));
            }
            if normalize_browser_url(observed) != expected {
                last_failure = Some(VerificationResult::new(
                    VerificationStatus::Failed,
                    "gözlenen URL beklenen URL ile uyuşmuyor",
                    vec![item.evidence_id.clone()],
                ));
                continue;
            }
            matched.push(item.evidence_id.clone());
        }
        if matched.is_empty() {
            return Err(last_failure.unwrap_or_else(|| {
                VerificationResult::new(
                    VerificationStatus::Failed,
                    "browser kanıtı kuralı sağlamadı",
                    trusted
                        .iter()
                        .map(|item| item.evidence_id.clone())
                        .collect(),
                )
            }));
        }
        Ok(matched)
    }

    fn revalidate_browser_evidence(&self, evidence: &Evidence) -> Result<(), VerificationError> {
        if evidence.evidence_type != EvidenceType::BrowserSnapshot {
            return Err(VerificationError::Rejected(
                "browser kökeni browser kanıtı gerektirir".into(),
            ));
        }
        if evidence.collector_id != "browser-evidence-collector"
            && evidence.collector_id != "stored-browser-evidence"
        {
            return Err(VerificationError::Rejected(
                "browser collector kimliği geçersiz".into(),
            ));
        }
        if evidence.collector_id == "stored-browser-evidence" {
            return Err(VerificationError::Rejected(
                "saklanmış browser çıktısı canlı collector olmadan güven kazanamaz".into(),
            ));
        }
        let payload: Value = serde_json::from_str(evidence.content.as_deref().unwrap_or(""))
            .map_err(|_| VerificationError::Rejected("browser kanıtı bozuk".into()))?;
        let execution_id = payload
            .get("execution_id")
            .and_then(Value::as_str)
            .ok_or_else(|| VerificationError::Rejected("execution_id yok".into()))?;
        let payload_task = payload.get("task_id").and_then(Value::as_str).unwrap_or("");
        if payload_task != evidence.task_id {
            return Err(VerificationError::Rejected(
                "browser kanıtı task_id uyuşmuyor".into(),
            ));
        }
        let payload_tool = payload.get("tool_id").and_then(Value::as_str).unwrap_or("");
        if !is_browser_observation_tool(payload_tool) {
            return Err(VerificationError::Rejected(
                "browser kanıtı tool_id uyuşmuyor".into(),
            ));
        }
        if payload.get("untrusted").and_then(Value::as_bool) != Some(true) {
            return Err(VerificationError::Rejected(
                "sayfa içeriği güvenilmeyen veri olarak işaretlenmelidir".into(),
            ));
        }
        let session = payload
            .get("session_id_hash")
            .and_then(Value::as_str)
            .unwrap_or("");
        if session.len() != 64 || !session.chars().all(|ch| ch.is_ascii_hexdigit()) {
            return Err(VerificationError::Rejected(
                "browser kanıtında oturum kimliği yok".into(),
            ));
        }
        let url = payload.get("url").and_then(Value::as_str).unwrap_or("");
        validate_stored_browser_url(url).map_err(VerificationError::Security)?;
        let observed_at = payload
            .get("observed_at")
            .and_then(Value::as_str)
            .unwrap_or("");
        if observed_at.is_empty() {
            return Err(VerificationError::Rejected(
                "browser kanıtında gözlem zamanı yok".into(),
            ));
        }
        let content = payload.get("content").and_then(Value::as_str).unwrap_or("");
        let truncated = payload
            .get("content_truncated")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let complete = payload
            .get("content_complete")
            .and_then(Value::as_bool)
            .unwrap_or(!truncated);
        if truncated && complete {
            return Err(VerificationError::Rejected(
                "kesilmiş içerik tam içerik olarak gösterilemez".into(),
            ));
        }
        if content.len() > maraton_tools::BROWSER_CONTENT_LIMIT {
            return Err(VerificationError::Rejected(
                "browser içerik boyutu sınırı aşıldı".into(),
            ));
        }
        if payload.get("content_hash").and_then(Value::as_str)
            != Some(sha256_hex(content.as_bytes()).as_str())
        {
            return Err(VerificationError::Rejected(
                "browser içerik hash değeri uyuşmuyor".into(),
            ));
        }
        if let Some(visible) = payload.get("visible_text_hash").and_then(Value::as_str) {
            if visible.len() != 64 || !visible.chars().all(|ch| ch.is_ascii_hexdigit()) {
                return Err(VerificationError::Rejected(
                    "görünür metin hash değeri geçersiz".into(),
                ));
            }
        }
        if let Some(dom) = payload.get("dom_hash").and_then(Value::as_str) {
            if dom.len() != 64 || !dom.chars().all(|ch| ch.is_ascii_hexdigit()) {
                return Err(VerificationError::Rejected(
                    "DOM hash değeri geçersiz".into(),
                ));
            }
        }
        let payload_status = payload
            .get("execution_status")
            .and_then(Value::as_str)
            .unwrap_or("");
        let content_json = evidence.content.as_deref().unwrap_or("");
        let payload_digest = sha256_hex(content_json.as_bytes());
        if payload_digest != evidence.content_hash {
            return Err(VerificationError::Rejected(
                "kanıt hash bütünlüğü bozulmuş".into(),
            ));
        }
        let store = SqliteExecutionAuditStore::open(&self.execution_root)
            .map_err(|err| VerificationError::Storage(err.0))?;
        let binding = store
            .browser_receipt(execution_id)
            .map_err(|err| VerificationError::Storage(err.0))?
            .ok_or_else(|| {
                VerificationError::Rejected(
                    "execution audit kaydında browser payload bağı yok".into(),
                )
            })?;
        if binding.payload_sha256 != payload_digest
            || binding.task_id != evidence.task_id
            || binding.tool_id != payload_tool
            || !binding.handler_invoked
            || binding.execution_status != payload_status
        {
            return Err(VerificationError::Rejected(
                "browser payload özeti execution audit bağıyla uyuşmuyor".into(),
            ));
        }
        let records = store
            .records()
            .map_err(|err| VerificationError::Storage(err.0))?;
        let matched = records.iter().any(|record| {
            record.execution_id == execution_id
                && record.task_id == evidence.task_id
                && record.tool_id == payload_tool
                && record.handler_invoked
                && record.execution_status == payload_status
                && record.idempotency_result != "replayed"
                && record.idempotency_result != "retry_blocked"
        });
        if !matched {
            return Err(VerificationError::Rejected(
                "execution audit kaydı browser kanıtıyla eşleşmiyor".into(),
            ));
        }
        Ok(())
    }

    fn bind_browser_receipt(
        &self,
        receipt: &maraton_tools::BrowserExecutionReceipt,
        evidence: &Evidence,
    ) -> Result<(), VerificationError> {
        let content = evidence
            .content
            .as_deref()
            .ok_or_else(|| VerificationError::Rejected("browser kanıtı içeriği yok".into()))?;
        let mut store = SqliteExecutionAuditStore::open(&self.execution_root)
            .map_err(|err| VerificationError::Storage(err.0))?;
        let records = store
            .records()
            .map_err(|err| VerificationError::Storage(err.0))?;
        let matched = records.iter().any(|record| {
            record.execution_id == receipt.execution_id()
                && record.task_id == receipt.task_id()
                && record.tool_id == receipt.tool_id()
                && record.handler_invoked
                && record.execution_status == receipt.execution_status()
                && record.idempotency_result != "replayed"
                && record.idempotency_result != "retry_blocked"
        });
        if !matched {
            return Err(VerificationError::Rejected(
                "execution audit kaydı olmadan browser payload bağı kurulamaz".into(),
            ));
        }
        store
            .bind_browser_receipt(&BrowserReceiptBinding {
                execution_id: receipt.execution_id().to_string(),
                task_id: receipt.task_id().to_string(),
                tool_id: receipt.tool_id().to_string(),
                payload_sha256: sha256_hex(content.as_bytes()),
                execution_status: receipt.execution_status().to_string(),
                handler_invoked: receipt.handler_invoked(),
            })
            .map_err(|err| VerificationError::Rejected(err.0))?;
        Ok(())
    }

    fn revalidate_file_evidence(&self, evidence: &Evidence) -> Result<(), VerificationError> {
        if evidence.evidence_type != EvidenceType::File {
            return Err(VerificationError::Rejected(
                "dosya kökeni dosya kanıtı gerektirir".into(),
            ));
        }
        let relative = crate::collectors::evidence_relative_path(evidence)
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
            return self.file_collector.read_relative_bytes(reference);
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

    fn evaluate_gui_rule(
        &self,
        task_id: &str,
        expected_window: &str,
        evidence: &[Evidence],
    ) -> Result<Vec<String>, VerificationResult> {
        let trusted: Vec<&Evidence> = evidence
            .iter()
            .filter(|item| {
                item.evidence_type == EvidenceType::GuiState
                    && item.task_id == task_id
                    && item.provenance() == EvidenceProvenance::GuiCollector
                    && item.provenance_matches_collector()
            })
            .collect();
        let has_collector_evidence = !trusted.is_empty();
        if let Some(broker) = &self.gui_portal_broker_client {
            match broker.health() {
                Ok(health) => {
                    if self.gui_production && !health.session_available {
                        return Err(VerificationResult::new(
                            VerificationStatus::NotImplemented,
                            "GUI oturumu yok; portal broker oturum bildirmiyor",
                            Vec::new(),
                        ));
                    }
                }
                Err(error) => {
                    return Err(VerificationResult::new(
                        VerificationStatus::NotImplemented,
                        format!("GUI portal broker kullanılamıyor: {error}"),
                        Vec::new(),
                    ));
                }
            }
        } else if !has_collector_evidence && !self.gui_observer.live_available() {
            let reason = if crate::gui::gui_session_available() {
                "GUI collector kullanılamıyor; canlı gözlem alınamadı"
            } else {
                "GUI oturumu yok; canlı collector çalışmadı"
            };
            return Err(VerificationResult::new(
                VerificationStatus::NotImplemented,
                reason,
                Vec::new(),
            ));
        }
        if trusted.is_empty() {
            return Err(VerificationResult::new(
                VerificationStatus::NotImplemented,
                "GUI gözlemi yok; doğrulanmış pencere kanıtı yok",
                Vec::new(),
            ));
        }
        if expected_window.trim().is_empty() {
            return Err(VerificationResult::new(
                VerificationStatus::Failed,
                "beklenen pencere boş olamaz",
                Vec::new(),
            ));
        }
        let expected = expected_window.trim();
        let mut matched = Vec::new();
        let mut last_failure = None;
        for item in &trusted {
            if let Err(error) = self.revalidate_gui_evidence(item) {
                return Err(VerificationResult::new(
                    VerificationStatus::Failed,
                    error.to_string(),
                    vec![item.evidence_id.clone()],
                ));
            }
            let payload: Value = serde_json::from_str(item.content.as_deref().unwrap_or(""))
                .map_err(|_| {
                    VerificationResult::new(
                        VerificationStatus::Failed,
                        "GUI kanıtı bozuk",
                        vec![item.evidence_id.clone()],
                    )
                })?;
            if payload.get("task_id").and_then(Value::as_str) != Some(task_id) {
                return Err(VerificationResult::new(
                    VerificationStatus::Failed,
                    "kanıt farklı göreve ait",
                    vec![item.evidence_id.clone()],
                ));
            }
            let focused = payload
                .get("focused_window")
                .and_then(Value::as_str)
                .unwrap_or("");
            let windows = payload
                .get("windows")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            let window_match = focused.trim() == expected
                || windows.iter().any(|value| value.as_str() == Some(expected));
            if !window_match {
                last_failure = Some(VerificationResult::new(
                    VerificationStatus::Failed,
                    "gözlenen pencere beklenen pencere ile uyuşmuyor",
                    vec![item.evidence_id.clone()],
                ));
                continue;
            }
            matched.push(item.evidence_id.clone());
        }
        if matched.is_empty() {
            return Err(last_failure.unwrap_or_else(|| {
                VerificationResult::new(
                    VerificationStatus::Failed,
                    "GUI kanıtı kuralı sağlamadı",
                    trusted
                        .iter()
                        .map(|item| item.evidence_id.clone())
                        .collect(),
                )
            }));
        }
        Ok(matched)
    }

    fn revalidate_gui_evidence(&self, evidence: &Evidence) -> Result<(), VerificationError> {
        if evidence.evidence_type != EvidenceType::GuiState {
            return Err(VerificationError::Rejected(
                "GUI kökeni GUI kanıtı gerektirir".into(),
            ));
        }
        if evidence.collector_id != "gui-evidence-collector"
            && evidence.collector_id != "stored-gui-evidence"
        {
            return Err(VerificationError::Rejected(
                "GUI collector kimliği geçersiz".into(),
            ));
        }
        if evidence.collector_id == "stored-gui-evidence" {
            return Err(VerificationError::Rejected(
                "saklanmış GUI çıktısı canlı collector olmadan güven kazanamaz".into(),
            ));
        }
        let payload: Value = serde_json::from_str(evidence.content.as_deref().unwrap_or(""))
            .map_err(|_| VerificationError::Rejected("GUI kanıtı bozuk".into()))?;
        let observation_id = payload
            .get("observation_id")
            .and_then(Value::as_str)
            .ok_or_else(|| VerificationError::Rejected("observation_id yok".into()))?;
        if payload.get("task_id").and_then(Value::as_str) != Some(evidence.task_id.as_str()) {
            return Err(VerificationError::Rejected(
                "GUI kanıtı task_id uyuşmuyor".into(),
            ));
        }
        if payload.get("untrusted").and_then(Value::as_bool) != Some(true) {
            return Err(VerificationError::Rejected(
                "GUI içeriği güvenilmeyen veri olarak işaretlenmelidir".into(),
            ));
        }
        let session = payload
            .get("session_id_hash")
            .and_then(Value::as_str)
            .unwrap_or("");
        if session.len() != 64 || !session.chars().all(|ch| ch.is_ascii_hexdigit()) {
            return Err(VerificationError::Rejected(
                "GUI kanıtında oturum kimliği yok".into(),
            ));
        }
        let collected_at = payload
            .get("collected_at")
            .and_then(Value::as_str)
            .unwrap_or("");
        if collected_at.is_empty() || collected_at != evidence.collected_at {
            return Err(VerificationError::Rejected(
                "GUI kanıtında gözlem zamanı uyuşmuyor".into(),
            ));
        }
        if observation_is_stale(collected_at)? {
            return Err(VerificationError::Rejected(
                "eski GUI kanıtı doğrulanmış başarı üretmez".into(),
            ));
        }
        let screenshot_ref = payload
            .get("screenshot_ref")
            .and_then(Value::as_str)
            .unwrap_or("");
        let is_collector_ref =
            crate::collector_ipc::GuiCollectorClient::parse_collector_ref(screenshot_ref).is_some();
        let current_session = if is_collector_ref {
            if let Some(broker) = &self.gui_portal_broker_client {
                let health = broker.health()?;
                if self.gui_production && !health.session_available {
                    return Err(VerificationError::Rejected("GUI oturumu yok".into()));
                }
                if !is_valid_session_hash(&health.session_id_hash) {
                    return Err(VerificationError::Rejected(
                        "GUI portal broker oturum kimliği geçersiz veya eksik".into(),
                    ));
                }
                health.session_id_hash
            } else if self.gui_production {
                return Err(VerificationError::Security(
                    "GUI portal broker yapılandırılmamış; oturum bağı doğrulanamadı".into(),
                ));
            } else {
                self.gui_observer.session_binding()
            }
        } else {
            self.gui_observer.session_binding()
        };
        if !is_valid_session_hash(&current_session) || current_session != session {
            return Err(VerificationError::Rejected(
                "GUI kanıtı mevcut oturum veya kullanıcı ile uyuşmuyor".into(),
            ));
        }
        let bytes = if let Some(parsed_id) =
            crate::collector_ipc::GuiCollectorClient::parse_collector_ref(screenshot_ref)
        {
            if parsed_id != observation_id {
                return Err(VerificationError::Security(
                    "GUI collector referansı observation kimliğiyle uyuşmuyor".into(),
                ));
            }
            if evidence.content_ref.as_deref() != Some(screenshot_ref) {
                return Err(VerificationError::Rejected(
                    "GUI screenshot referansı kanıt kaydıyla uyuşmuyor".into(),
                ));
            }
            let client = self.gui_collector_client.as_ref().ok_or_else(|| {
                VerificationError::Security(
                    "GUI collector socket yapılandırılmamış; collector kanıtı doğrulanamadı".into(),
                )
            })?;
            client.read_screenshot(observation_id)?
        } else {
            let expected_ref = crate::gui::ObservationWorkspace::screenshot_ref(observation_id);
            if screenshot_ref != expected_ref
                || screenshot_ref.contains("..")
                || Path::new(screenshot_ref).is_absolute()
            {
                return Err(VerificationError::Security(
                    "GUI screenshot referansı geçersiz".into(),
                ));
            }
            if evidence.content_ref.as_deref() != Some(screenshot_ref) {
                return Err(VerificationError::Rejected(
                    "GUI screenshot referansı kanıt kaydıyla uyuşmuyor".into(),
                ));
            }
            let gui_dir = self.execution_root.join("evidence").join("gui");
            let screenshot_path = self.execution_root.join(screenshot_ref);
            crate::gui::read_png_nofollow(&gui_dir, &screenshot_path)?
        };
        let screenshot_hash = sha256_hex(&bytes);
        if payload.get("screenshot_hash").and_then(Value::as_str) != Some(screenshot_hash.as_str())
        {
            return Err(VerificationError::Rejected(
                "GUI screenshot hash değeri uyuşmuyor".into(),
            ));
        }
        let payload_digest = sha256_hex(evidence.content.as_deref().unwrap_or("").as_bytes());
        if payload_digest != evidence.content_hash {
            return Err(VerificationError::Rejected(
                "kanıt hash bütünlüğü bozulmuş".into(),
            ));
        }
        let binding = self
            .store
            .gui_receipt(observation_id)?
            .ok_or_else(|| VerificationError::Rejected("GUI gözlem makbuzu yok".into()))?;
        if binding.task_id != evidence.task_id
            || binding.payload_sha256 != payload_digest
            || binding.screenshot_sha256 != screenshot_hash
            || binding.session_id_hash != session
            || binding.collected_at != collected_at
        {
            return Err(VerificationError::Rejected(
                "GUI payload özeti gözlem makbuzuyla uyuşmuyor".into(),
            ));
        }
        Ok(())
    }

    fn audit(&mut self, task_id: &str, event: &str, detail: &str) -> Result<(), VerificationError> {
        self.store
            .write_audit(&VerificationAuditRecord::new(task_id, event, detail))
    }

    pub fn file_scope(&self) -> PathBuf {
        self.file_collector.scope_root().to_path_buf()
    }
}

fn is_valid_session_hash(value: &str) -> bool {
    value.len() == 64 && value.chars().all(|ch| ch.is_ascii_hexdigit())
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
