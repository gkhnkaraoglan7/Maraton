//! MARATON Core koordinasyonu. Üretim görev yürütmesi Rust Core ve yerel Qwen üzerindedir.
//! Agent Loop model kararlarını işler. Araç yürütmesi Core → Gateway → Policy → Executor zincirindedir.

mod agent_loop;
mod decision;
mod error;
mod later_ctx;
mod learning_ctx;
mod limits;
mod memory_ctx;
mod planner;
mod prompt;
mod research_ctx;
mod task;

pub use decision::ModelDecision;
pub use error::CoreError;
pub use limits::AgentLimits;
pub use planner::{ModelPlan, PlanStep, ValidatedPlan};
pub use prompt::agent_system_prompt;
pub use task::{StepRecord, Task, TaskStatus, ToolCallCandidate};

use crate::later_ctx::install_later_tools;
pub use crate::later_ctx::{finish_worker_job, take_next_queued_job};
use crate::learning_ctx::install_learning_tools;
use crate::memory_ctx::install_memory_tools;
use crate::research_ctx::install_research_tools;
use maraton_memory::{MemoryEngine, MemoryHub, MemoryReader};
#[cfg(feature = "test-support")]
use maraton_model::DisconnectedModelClient;
use maraton_model::{
    load_model_config, reject_unknown_parameters, validate_tool_call, ChatRequest, ChatResponse,
    ConversationContext, DefaultHistoryCompactor, ModelClient, ModelError, OpenAiCompatibleClient,
    ValidatedToolCall,
};
use maraton_policy::{load_policy_config, PolicyEngine};
use maraton_tools::{
    install_browser_catalog, install_creator_tools, install_os_catalog, load_active_created_tools,
    CreatedToolHub, ExecutionCancel, GatewayResult, ProjectScope, ToolGateway, ToolHandler,
    ToolRegistry,
};
use maraton_verification::{VerificationEngine, VerificationRule};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

pub struct MaratonCore {
    pub policy: Rc<PolicyEngine>,
    pub gateway: ToolGateway,
    memory: Arc<MemoryHub>,
    created_tools: Arc<CreatedToolHub>,
    model: Box<dyn ModelClient>,
    context: ConversationContext,
    verifier: VerificationEngine,
    context_limit: usize,
    output_reserve: usize,
    project_root: PathBuf,
    memory_root: PathBuf,
    agent_limits: AgentLimits,
    tasks: HashMap<String, Task>,
    production_locked: bool,
}

impl MaratonCore {
    pub fn open(project_root: &Path) -> Result<Self, CoreError> {
        Self::open_configured(project_root)
    }

    pub fn open_configured(project_root: &Path) -> Result<Self, CoreError> {
        Self::open_configured_with_roots(project_root, &default_memory_root())
    }

    pub fn open_configured_with_roots(
        project_root: &Path,
        memory_root: &Path,
    ) -> Result<Self, CoreError> {
        let models_override = std::env::var_os("MARATON_MODELS_CONFIG")
            .filter(|value| !value.is_empty())
            .map(std::path::PathBuf::from);
        let model_config = load_model_config(models_override.as_deref(), None)
            .map_err(|err| CoreError::Model(err.to_string()))?;
        if model_config.model != "Qwen3.5-9B" || model_config.provider_kind != "llama-cpp" {
            return Err(CoreError::Model(
                "üretim yolu yalnızca yapılandırılmış yerel Qwen3.5-9B kullanır".into(),
            ));
        }
        let client = OpenAiCompatibleClient::new(model_config.clone())
            .map_err(|err| CoreError::Model(err.to_string()))?;
        Self::assemble(
            project_root,
            memory_root,
            Box::new(client),
            model_config.context_limit as usize,
            model_config.max_tokens as usize,
            true,
        )
    }

    pub fn open_with_roots(project_root: &Path, memory_root: &Path) -> Result<Self, CoreError> {
        Self::open_configured_with_roots(project_root, memory_root)
    }

    /// Test ve dependency injection içindir. Yalnızca `test-support` özelliğiyle derlenir.
    #[cfg(feature = "test-support")]
    pub fn open_with_model(
        project_root: &Path,
        model: Box<dyn ModelClient>,
        context_limit: usize,
    ) -> Result<Self, CoreError> {
        Self::assemble(
            project_root,
            project_root,
            model,
            context_limit,
            1536,
            false,
        )
    }

    /// Bağlantısız istemci. Yalnızca test veya geliştirme kullanımı içindir.
    #[cfg(feature = "test-support")]
    pub fn open_disconnected(project_root: &Path) -> Result<Self, CoreError> {
        Self::open_with_model(project_root, Box::new(DisconnectedModelClient), 4096)
    }

    fn assemble(
        project_root: &Path,
        memory_root: &Path,
        model: Box<dyn ModelClient>,
        context_limit: usize,
        output_reserve: usize,
        production_locked: bool,
    ) -> Result<Self, CoreError> {
        let config = load_policy_config(None, None).map_err(|err| CoreError::Policy(err.0))?;
        let policy = Rc::new(PolicyEngine::new(config));
        let mut gateway = ToolGateway::from_shared_policy(ToolRegistry::new(), Rc::clone(&policy));
        gateway
            .open_execution_audit(project_root)
            .map_err(CoreError::Task)?;
        install_os_catalog(&mut gateway, project_root).map_err(CoreError::Task)?;
        install_browser_catalog(&mut gateway, project_root).map_err(CoreError::Task)?;
        let memory = Arc::new(
            MemoryHub::open(memory_root).map_err(|err| CoreError::Memory(err.to_string()))?,
        );
        install_memory_tools(&mut gateway, Arc::clone(&memory)).map_err(CoreError::Task)?;
        let created_tools = Arc::new(CreatedToolHub::open(memory_root).map_err(CoreError::Task)?);
        install_creator_tools(&mut gateway, project_root, Arc::clone(&created_tools))
            .map_err(CoreError::Task)?;
        install_research_tools(&mut gateway, Arc::clone(&memory), project_root)
            .map_err(CoreError::Task)?;
        install_learning_tools(&mut gateway, Arc::clone(&memory)).map_err(CoreError::Task)?;
        install_later_tools(&mut gateway, project_root, memory_root).map_err(CoreError::Task)?;
        let verifier =
            VerificationEngine::open_production_with_file_scope(project_root, project_root)
                .map_err(|err| CoreError::Verification(err.to_string()))?;
        Ok(Self {
            policy,
            gateway,
            memory,
            created_tools,
            model,
            context: ConversationContext::new(context_limit),
            verifier,
            context_limit,
            output_reserve,
            project_root: project_root.to_path_buf(),
            memory_root: memory_root.to_path_buf(),
            agent_limits: AgentLimits::default(),
            tasks: HashMap::new(),
            production_locked,
        })
    }

    pub fn project_root(&self) -> &Path {
        &self.project_root
    }

    pub fn memory_root(&self) -> &Path {
        &self.memory_root
    }

    pub fn context_limit(&self) -> usize {
        self.context_limit
    }

    pub fn output_reserve(&self) -> usize {
        self.output_reserve
    }

    pub fn shared_memory(&self) -> Arc<MemoryHub> {
        Arc::clone(&self.memory)
    }

    pub fn with_memory<T>(
        &self,
        f: impl FnOnce(&MemoryReader<'_>) -> Result<T, CoreError>,
    ) -> Result<T, CoreError> {
        let mut outcome: Option<Result<T, CoreError>> = None;
        self.memory
            .with_reader(|reader| {
                outcome = Some(f(reader));
                Ok(())
            })
            .map_err(|err| CoreError::Memory(err.to_string()))?;
        outcome.unwrap_or_else(|| {
            Err(CoreError::Memory(
                "bellek okuma işlemi sonuç üretmedi".into(),
            ))
        })
    }

    pub fn with_memory_mut<T>(
        &self,
        f: impl FnOnce(&mut MemoryEngine) -> Result<T, CoreError>,
    ) -> Result<T, CoreError> {
        let mut outcome: Option<Result<T, CoreError>> = None;
        self.memory
            .with_writer_mut(|engine| {
                outcome = Some(f(engine));
                Ok(())
            })
            .map_err(|err| CoreError::Memory(err.to_string()))?;
        outcome.unwrap_or_else(|| {
            Err(CoreError::Memory(
                "bellek yazma işlemi sonuç üretmedi".into(),
            ))
        })
    }

    pub fn model(&self) -> &dyn ModelClient {
        self.model.as_ref()
    }

    pub fn shares_policy_with_gateway(&self) -> bool {
        Rc::ptr_eq(&self.policy, &self.gateway.shared_policy())
    }

    /// Model değişimi üretim API'sinde yoktur. Test-support yalnızca enjekte Core için izin verir.
    #[cfg(feature = "test-support")]
    pub fn set_model(&mut self, model: Box<dyn ModelClient>) -> Result<(), CoreError> {
        if self.production_locked {
            return Err(CoreError::Model(
                "üretimde model değiştirilemez; yalnızca yapılandırılmış Qwen3.5-9B kullanılır"
                    .into(),
            ));
        }
        self.model = model;
        Ok(())
    }

    pub fn context(&self) -> &ConversationContext {
        &self.context
    }

    pub fn context_mut(&mut self) -> &mut ConversationContext {
        &mut self.context
    }

    pub fn verifier(&self) -> &VerificationEngine {
        &self.verifier
    }

    pub fn set_task_verification_rules(
        &mut self,
        task_id: &str,
        rules: Vec<VerificationRule>,
    ) -> Result<(), CoreError> {
        if !self.tasks.contains_key(task_id) {
            return Err(CoreError::Task(format!("görev bulunamadı: {task_id}")));
        }
        for rule in &rules {
            match rule {
                VerificationRule::FileHash {
                    relative_path,
                    expected_sha256,
                    ..
                } => {
                    self.verifier
                        .validate_file_hash_rule(relative_path, expected_sha256)
                        .map_err(|err| CoreError::Verification(err.to_string()))?;
                }
                VerificationRule::CommandOutput { .. } => {}
                VerificationRule::BrowserSnapshot { expected_url } => {
                    if expected_url.trim().is_empty() {
                        return Err(CoreError::Verification(
                            "BrowserSnapshot kuralı beklenen URL ister".into(),
                        ));
                    }
                }
                VerificationRule::GuiState { expected_window } => {
                    if expected_window.trim().is_empty() {
                        return Err(CoreError::Verification(
                            "GuiState kuralı beklenen pencere ister".into(),
                        ));
                    }
                }
            }
        }
        let task = self
            .tasks
            .get_mut(task_id)
            .ok_or_else(|| CoreError::Task(format!("görev bulunamadı: {task_id}")))?;
        task.verification_rules = rules
            .into_iter()
            .map(|rule| match rule {
                VerificationRule::FileHash {
                    relative_path,
                    expected_sha256,
                    expected_content,
                } => VerificationRule::FileHash {
                    relative_path,
                    expected_sha256: expected_sha256.trim().to_ascii_lowercase(),
                    expected_content,
                },
                VerificationRule::CommandOutput {
                    expected_exit_code,
                    stdout_contains,
                } => VerificationRule::CommandOutput {
                    expected_exit_code,
                    stdout_contains,
                },
                VerificationRule::BrowserSnapshot { expected_url } => {
                    VerificationRule::BrowserSnapshot {
                        expected_url: expected_url.trim().to_string(),
                    }
                }
                VerificationRule::GuiState { expected_window } => VerificationRule::GuiState {
                    expected_window: expected_window.trim().to_string(),
                },
            })
            .collect();
        task.verified_success = false;
        Ok(())
    }

    pub fn collect_task_gui_evidence(
        &mut self,
        task_id: &str,
    ) -> Result<maraton_verification::Evidence, CoreError> {
        if !self.tasks.contains_key(task_id) {
            return Err(CoreError::Task(format!("görev bulunamadı: {task_id}")));
        }
        self.verifier
            .collect_gui(task_id)
            .map_err(|err| CoreError::Verification(err.to_string()))
    }

    pub fn collect_task_file_evidence(
        &mut self,
        task_id: &str,
        relative_path: &str,
    ) -> Result<maraton_verification::Evidence, CoreError> {
        if !self.tasks.contains_key(task_id) {
            return Err(CoreError::Task(format!("görev bulunamadı: {task_id}")));
        }
        self.verifier
            .collect_file(task_id, relative_path)
            .map_err(|err| CoreError::Verification(err.to_string()))
    }

    pub(crate) fn collect_task_command_evidence(
        &mut self,
        result: &maraton_tools::ExecutionResult,
    ) -> Result<(), CoreError> {
        if result.tool_id != "terminal.run" || !result.handler_invoked {
            return Ok(());
        }
        if result.status != maraton_tools::ExecutionStatus::Succeeded {
            return Ok(());
        }
        let receipt = self
            .gateway
            .issue_command_receipt(result)
            .map_err(CoreError::Verification)?;
        self.verifier
            .collect_command(&receipt)
            .map(|_| ())
            .map_err(|err| CoreError::Verification(err.to_string()))
    }

    pub(crate) async fn collect_task_browser_evidence(
        &mut self,
        result: &maraton_tools::ExecutionResult,
    ) -> Result<(), CoreError> {
        if !maraton_tools::is_browser_observation_tool(&result.tool_id) || !result.handler_invoked {
            return Ok(());
        }
        if result.status != maraton_tools::ExecutionStatus::Succeeded {
            return Ok(());
        }
        let receipt = self
            .gateway
            .issue_browser_receipt(result)
            .await
            .map_err(CoreError::Verification)?;
        self.verifier
            .collect_browser(&receipt)
            .map(|_| ())
            .map_err(|err| CoreError::Verification(err.to_string()))
    }

    pub fn execution_enabled(&self) -> bool {
        true
    }

    pub fn reload_created_tools(&mut self) -> Result<(), CoreError> {
        let scope = ProjectScope::new(&self.project_root).map_err(CoreError::Task)?;
        load_active_created_tools(&mut self.gateway, &scope, &self.created_tools)
            .map_err(CoreError::Task)
    }

    pub fn grant_session_tool(&mut self, tool_id: &str) -> Result<(), CoreError> {
        const ALLOWED: [&str; 4] = [
            "fs.write_file",
            "fs.create_directory",
            "fs.copy_file",
            "fs.move_file",
        ];
        if !ALLOWED.contains(&tool_id) {
            return Err(CoreError::Task(format!("oturum aracı açılamaz: {tool_id}")));
        }
        maraton_tools::enable_tool(&mut self.gateway, tool_id).map_err(CoreError::Task)
    }

    pub fn register_tool_handler(
        &mut self,
        tool_id: &str,
        handler: Arc<dyn ToolHandler>,
    ) -> Result<(), CoreError> {
        if self.production_locked {
            return Err(CoreError::Task(
                "üretim Core handler değişikliğini kabul etmez".into(),
            ));
        }
        if self.gateway.registry().find(tool_id).is_none() {
            return Err(CoreError::Task(format!("handler için araç yok: {tool_id}")));
        }
        self.gateway.register_handler(tool_id, handler);
        Ok(())
    }

    pub(crate) fn bind_execution_cancel(
        request: &maraton_model::CancellationToken,
        task: &maraton_model::CancellationToken,
    ) -> ExecutionCancel {
        let cancel = ExecutionCancel::new();
        if request.is_cancelled() || task.is_cancelled() {
            cancel.cancel();
        }
        cancel
    }

    pub fn model_tool_catalog(&self, granted_permissions: HashSet<String>) -> Vec<Value> {
        self.gateway
            .list_tools_for_model(granted_permissions, None)
            .into_iter()
            .map(|view| {
                json!({
                    "type": "function",
                    "function": {
                        "name": view.tool_id,
                        "description": view.description,
                        "parameters": compact_model_schema(&view.input_schema),
                    }
                })
            })
            .collect()
    }

    pub async fn ask_model(
        &mut self,
        granted_permissions: HashSet<String>,
        cancellation: &maraton_model::CancellationToken,
    ) -> Result<ChatResponse, ModelError> {
        let tools = if self.model.provider_status().tool_calling {
            self.model_tool_catalog(granted_permissions)
        } else {
            Vec::new()
        };
        let prepared = self.context.ensure_request_budget(
            &tools,
            self.output_reserve,
            Some(&DefaultHistoryCompactor),
        )?;
        let request = ChatRequest {
            messages: prepared.messages().to_vec(),
            model: {
                let name = self.model.provider_status().model;
                if name.is_empty() {
                    None
                } else {
                    Some(name)
                }
            },
            tools,
            tool_choice: Some(maraton_model::ToolChoice::Auto),
            temperature: None,
            max_tokens: Some(self.output_reserve as u32),
            timeout_ms: self.agent_limits.model_timeout_ms,
            stream: false,
            enable_thinking: None,
        };
        if request.messages.is_empty() {
            return Err(ModelError::Invalid("konuşma bağlamı boş".into()));
        }
        self.model.verify_ready(cancellation).await?;
        self.ensure_server_context(cancellation).await?;
        self.model.chat(&request, cancellation).await
    }

    pub(crate) async fn ensure_server_context(
        &self,
        cancellation: &maraton_model::CancellationToken,
    ) -> Result<(), ModelError> {
        if let Some(server_limit) = self.model.server_context_limit(cancellation).await? {
            if (server_limit as usize) < self.context_limit {
                return Err(ModelError::ModelUnavailable(format!(
                    "llama-server context {server_limit} Core context_limit {} değerinden küçük",
                    self.context_limit
                )));
            }
        }
        Ok(())
    }

    pub fn parse_model_tool_calls(
        &self,
        response: &ChatResponse,
        granted_permissions: HashSet<String>,
    ) -> Result<Vec<ValidatedToolCall>, ModelError> {
        let catalog: HashSet<String> = self
            .gateway
            .list_tools_for_model(granted_permissions, None)
            .into_iter()
            .map(|view| view.tool_id)
            .collect();
        let mut seen = HashSet::new();
        let mut validated = Vec::new();
        for call in &response.tool_calls {
            let raw = json!({
                "call_id": call.call_id,
                "tool_id": call.tool_id,
                "arguments": call.arguments,
            });
            let call = validate_tool_call(&raw, &catalog, &mut seen)?;
            if let Some(tool) = self.gateway.registry().find(&call.tool_id) {
                reject_unknown_parameters(&call.arguments, &tool.input_schema)?;
            }
            validated.push(call);
        }
        Ok(validated)
    }

    pub(crate) fn visible_tool_ids(&self, granted_permissions: HashSet<String>) -> HashSet<String> {
        self.gateway
            .list_tools_for_model(granted_permissions, None)
            .into_iter()
            .map(|view| view.tool_id)
            .collect()
    }

    pub fn prepare_validated_calls(
        &mut self,
        calls: &[ValidatedToolCall],
        granted_permissions: HashSet<String>,
    ) -> Vec<GatewayResult> {
        calls
            .iter()
            .map(|call| {
                self.gateway.prepare_call(maraton_tools::PrepareCall {
                    tool_id: &call.tool_id,
                    arguments: &call.arguments,
                    granted_permissions: granted_permissions.clone(),
                    approval_id: None,
                    requested_risk_level: None,
                    raw_model_text: None,
                    policy_scope: None,
                })
            })
            .collect()
    }
}

fn compact_model_schema(schema: &Value) -> Value {
    match schema {
        Value::Object(map) => {
            let mut compact = serde_json::Map::new();
            if let Some(Value::Object(properties)) = map.get("properties") {
                let mut compact_properties = serde_json::Map::new();
                for (name, property_schema) in properties {
                    compact_properties.insert(name.clone(), compact_model_schema(property_schema));
                }
                compact.insert("properties".to_string(), Value::Object(compact_properties));
            }
            for (key, value) in map {
                if key == "properties" {
                    continue;
                }
                if matches!(
                    key.as_str(),
                    "minLength"
                        | "maxLength"
                        | "additionalProperties"
                        | "title"
                        | "description"
                        | "examples"
                        | "$schema"
                ) {
                    continue;
                }
                compact.insert(key.clone(), compact_model_schema(value));
            }
            Value::Object(compact)
        }
        Value::Array(items) => Value::Array(items.iter().map(compact_model_schema).collect()),
        other => other.clone(),
    }
}

pub fn default_memory_root() -> PathBuf {
    if let Ok(value) = std::env::var("MARATON_MEMORY_ROOT") {
        if !value.trim().is_empty() {
            return PathBuf::from(value);
        }
    }
    repo_root().join("data").join("memory")
}

pub fn default_project_root() -> PathBuf {
    std::env::current_dir().unwrap_or_else(|_| repo_root())
}

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../..")
        .canonicalize()
        .unwrap_or_else(|_| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../.."))
}
