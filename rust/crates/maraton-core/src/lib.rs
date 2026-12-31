//! MARATON Core koordinasyonu. Varsayılan çalışma zamanı henüz Rust değildir.
//! Agent Loop model kararlarını işler. Araç yürütmesi Core → Gateway → Policy → Executor zincirindedir.

mod agent_loop;
mod decision;
mod error;
mod limits;
mod planner;
mod prompt;
mod task;

pub use decision::ModelDecision;
pub use error::CoreError;
pub use limits::AgentLimits;
pub use planner::{ModelPlan, PlanStep, ValidatedPlan};
pub use prompt::agent_system_prompt;
pub use task::{StepRecord, Task, TaskStatus, ToolCallCandidate};

use maraton_memory::MemoryEngine;
#[cfg(feature = "test-support")]
use maraton_model::DisconnectedModelClient;
use maraton_model::{
    load_model_config, reject_unknown_parameters, validate_tool_call, ChatRequest, ChatResponse,
    ConversationContext, ModelClient, ModelError, OpenAiCompatibleClient, ValidatedToolCall,
};
use maraton_policy::{load_policy_config, PolicyEngine};
use maraton_tools::{
    install_browser_catalog, install_os_catalog, ExecutionCancel, GatewayResult, ToolGateway,
    ToolHandler, ToolRegistry,
};
use maraton_verification::{VerificationEngine, VerificationRule};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::rc::Rc;
use std::sync::Arc;

pub struct MaratonCore {
    pub policy: Rc<PolicyEngine>,
    pub gateway: ToolGateway,
    pub memory: MemoryEngine,
    model: Box<dyn ModelClient>,
    context: ConversationContext,
    verifier: VerificationEngine,
    context_limit: usize,
    agent_limits: AgentLimits,
    tasks: HashMap<String, Task>,
    #[cfg_attr(not(feature = "test-support"), allow(dead_code))]
    production_locked: bool,
}

impl MaratonCore {
    pub fn open(memory_root: &Path) -> Result<Self, CoreError> {
        Self::open_configured(memory_root)
    }

    pub fn open_configured(memory_root: &Path) -> Result<Self, CoreError> {
        let model_config =
            load_model_config(None, None).map_err(|err| CoreError::Model(err.to_string()))?;
        if model_config.model != "Qwen3.5-9B" || model_config.provider_kind != "llama-cpp" {
            return Err(CoreError::Model(
                "üretim yolu yalnızca yapılandırılmış yerel Qwen3.5-9B kullanır".into(),
            ));
        }
        let client = OpenAiCompatibleClient::new(model_config.clone())
            .map_err(|err| CoreError::Model(err.to_string()))?;
        Self::assemble(
            memory_root,
            Box::new(client),
            model_config.context_limit as usize,
            true,
        )
    }

    /// Test ve dependency injection içindir. Yalnızca `test-support` özelliğiyle derlenir.
    #[cfg(feature = "test-support")]
    pub fn open_with_model(
        memory_root: &Path,
        model: Box<dyn ModelClient>,
        context_limit: usize,
    ) -> Result<Self, CoreError> {
        Self::assemble(memory_root, model, context_limit, false)
    }

    /// Bağlantısız istemci. Yalnızca test veya geliştirme kullanımı içindir.
    #[cfg(feature = "test-support")]
    pub fn open_disconnected(memory_root: &Path) -> Result<Self, CoreError> {
        Self::open_with_model(memory_root, Box::new(DisconnectedModelClient), 4096)
    }

    fn assemble(
        memory_root: &Path,
        model: Box<dyn ModelClient>,
        context_limit: usize,
        production_locked: bool,
    ) -> Result<Self, CoreError> {
        let config = load_policy_config(None, None).map_err(|err| CoreError::Policy(err.0))?;
        let policy = Rc::new(PolicyEngine::new(config));
        let mut gateway = ToolGateway::from_shared_policy(ToolRegistry::new(), Rc::clone(&policy));
        gateway
            .open_execution_audit(memory_root)
            .map_err(CoreError::Task)?;
        install_os_catalog(&mut gateway, memory_root).map_err(CoreError::Task)?;
        install_browser_catalog(&mut gateway, memory_root).map_err(CoreError::Task)?;
        let memory =
            MemoryEngine::open(memory_root).map_err(|err| CoreError::Memory(err.to_string()))?;
        let verifier = VerificationEngine::open(memory_root)
            .map_err(|err| CoreError::Verification(err.to_string()))?;
        Ok(Self {
            policy,
            gateway,
            memory,
            model,
            context: ConversationContext::new(context_limit),
            verifier,
            context_limit,
            agent_limits: AgentLimits::default(),
            tasks: HashMap::new(),
            production_locked,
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
        let task = self
            .tasks
            .get_mut(task_id)
            .ok_or_else(|| CoreError::Task(format!("görev bulunamadı: {task_id}")))?;
        task.verification_rules = rules;
        task.verified_success = false;
        Ok(())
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

    pub fn execution_enabled(&self) -> bool {
        true
    }

    pub fn register_tool_handler(
        &mut self,
        tool_id: &str,
        handler: Arc<dyn ToolHandler>,
    ) -> Result<(), CoreError> {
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
                        "parameters": view.input_schema,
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
        let prepared = self.context.ensure_budget(None)?;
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
            tools: if self.model.provider_status().tool_calling {
                self.model_tool_catalog(granted_permissions)
            } else {
                Vec::new()
            },
            tool_choice: Some(maraton_model::ToolChoice::Auto),
            temperature: None,
            max_tokens: None,
            timeout_ms: self.agent_limits.model_timeout_ms,
            stream: false,
        };
        if request.messages.is_empty() {
            return Err(ModelError::Invalid("konuşma bağlamı boş".into()));
        }
        self.model.verify_ready(cancellation).await?;
        self.model.chat(&request, cancellation).await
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

    pub fn prepare_validated_calls(
        &mut self,
        calls: &[ValidatedToolCall],
        granted_permissions: HashSet<String>,
    ) -> Vec<GatewayResult> {
        calls
            .iter()
            .map(|call| {
                self.gateway.prepare_call(
                    &call.tool_id,
                    &call.arguments,
                    granted_permissions.clone(),
                    None,
                    None,
                    None,
                    None,
                )
            })
            .collect()
    }
}
