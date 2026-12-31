use crate::decision::{classify_model_response, ModelDecision};
use crate::error::CoreError;
use crate::memory_ctx::{memory_data_message, relevant_memory_hits};
use crate::task::{Task, TaskStatus, ToolCallCandidate};
use crate::MaratonCore;
use maraton_model::{
    clip_tool_context, measure_request_budget, CancellationToken, ChatRequest, ChatResponse,
    DefaultHistoryCompactor, HistoryCompactor, ModelError, ToolCallRequest, ToolChoice,
    CONTEXT_SAFETY_MARGIN, TOKEN_ESTIMATE_KIND, TOKEN_SERVER_KIND,
};
use maraton_tools::{ExecutionCancel, ExecutionStatus, InvokeRequest};
use serde_json::json;
use std::collections::HashSet;
use std::time::{Duration, Instant};

const REASONING_CONTINUE_PROMPT: &str = "İç düşünce nihai cevap değildir. Kullanıcıya yönelik content veya yapılandırılmış tool_calls üret. Reasoning metnini tekrar etme.";
const TRUNCATED_CONTINUE_PROMPT: &str = "Önceki model çıktısı token sınırında kesildi. Kesilmiş metin nihai cevap değildir. Görevi araç çağrısı veya kısa nihai cevapla sürdür.";
const PLAN_CONTINUE_PROMPT: &str = "Plan kaydedildi. Aynı planı tekrarlama. Uygun araç varsa yapılandırılmış tool_calls ile ilk adımı uygula. Araç yoksa kısa nihai cevap veya needs_user_input ver.";

impl MaratonCore {
    pub fn create_task(&mut self, goal: impl Into<String>) -> Result<String, CoreError> {
        let goal = goal.into();
        if goal.trim().is_empty() {
            return Err(CoreError::Task("görev hedefi boş olamaz".into()));
        }
        let limits = self.agent_limits.validate().map_err(CoreError::Task)?;
        let mut task = Task::with_context_limit(goal.clone(), limits, self.context_limit);
        task.context
            .set_system(crate::prompt::agent_system_prompt());
        task.context.push_user(goal);
        task.sync_context_messages();
        let id = task.id.clone();
        self.tasks.insert(id.clone(), task);
        Ok(id)
    }

    pub fn task_status(&self, task_id: &str) -> Result<Task, CoreError> {
        self.tasks
            .get(task_id)
            .cloned()
            .ok_or_else(|| CoreError::Task(format!("görev bulunamadı: {task_id}")))
    }

    pub fn approve_task(&mut self, task_id: &str, approval_id: &str) -> Result<(), CoreError> {
        let task = self.task_mut(task_id)?;
        if task.status != TaskStatus::AwaitingApproval {
            return Err(CoreError::Task("görev onay beklemiyor".into()));
        }
        let Some(pending) = task.pending_approval_id.as_deref() else {
            return Err(CoreError::Task("bekleyen onay yok".into()));
        };
        if pending != approval_id {
            return Err(CoreError::Task(
                "onay kimliği bekleyen çağrıyla eşleşmiyor".into(),
            ));
        }
        task.granted_approval_id = Some(approval_id.to_string());
        task.transition(TaskStatus::Running)?;
        Ok(())
    }

    pub fn cancel_task(&mut self, task_id: &str) -> Result<(), CoreError> {
        let task = self
            .tasks
            .get_mut(task_id)
            .ok_or_else(|| CoreError::Task(format!("görev bulunamadı: {task_id}")))?;
        task.cancel();
        task.sync_context_messages();
        Ok(())
    }

    pub fn set_agent_limits(
        &mut self,
        limits: crate::limits::AgentLimits,
    ) -> Result<(), CoreError> {
        let limits = limits.validate().map_err(CoreError::Task)?;
        self.agent_limits = limits;
        Ok(())
    }

    pub fn agent_limits(&self) -> crate::limits::AgentLimits {
        self.agent_limits
    }

    pub async fn run_task(
        &mut self,
        task_id: &str,
        granted_permissions: HashSet<String>,
        cancellation: &CancellationToken,
    ) -> Result<Task, CoreError> {
        if !self.tasks.contains_key(task_id) {
            return Err(CoreError::Task(format!("görev bulunamadı: {task_id}")));
        }
        let outcome = self
            .drive_task(task_id, granted_permissions, cancellation)
            .await;
        if let Some(task) = self.tasks.get_mut(task_id) {
            task.sync_context_messages();
        }
        let completion_claim = self
            .tasks
            .get(task_id)
            .map(|task| task.completion_claim)
            .unwrap_or(false);
        if completion_claim {
            self.apply_verification(task_id);
        } else if let Some(task) = self.tasks.get_mut(task_id) {
            task.verified_success = false;
        }
        self.record_task_experience(task_id);
        outcome?;
        self.task_status(task_id)
    }

    async fn drive_task(
        &mut self,
        task_id: &str,
        granted_permissions: HashSet<String>,
        cancellation: &CancellationToken,
    ) -> Result<(), CoreError> {
        {
            let task = self.task_mut(task_id)?;
            if task.status.is_terminal() || task.status.is_paused() {
                return Ok(());
            }
            if task.cancelled || cancellation.is_cancelled() || task.cancel_token.is_cancelled() {
                task.cancel();
                return Ok(());
            }
            if task.status == TaskStatus::Created {
                task.transition(TaskStatus::Running)?;
                task.mark_started();
            }
        }
        self.inject_task_memory(task_id)?;
        self.resume_approved_tool(task_id, granted_permissions.clone(), cancellation)
            .await?;
        if self.task_ref(task_id)?.status.is_paused()
            || self.task_ref(task_id)?.status.is_terminal()
        {
            return Ok(());
        }

        loop {
            if let LoopStopOrContinue::Done = self.guard_loop(task_id, cancellation)? {
                return Ok(());
            }
            {
                let task = self.task_mut(task_id)?;
                if task.status == TaskStatus::Planning {
                    task.transition(TaskStatus::Running)?;
                }
                if task.status == TaskStatus::AwaitingToolExecution {
                    task.transition(TaskStatus::Running)?;
                }
                if task.status != TaskStatus::Running {
                    task.transition(TaskStatus::Running)?;
                }
            }

            let response = match self
                .call_task_model(task_id, granted_permissions.clone(), cancellation)
                .await
            {
                Ok(response) => response,
                Err(ModelError::Cancelled) => {
                    if self.stop_if_cancelled_or_timed_out(task_id, cancellation)? {
                        return Ok(());
                    }
                    self.task_mut(task_id)?.cancel();
                    return Ok(());
                }
                Err(
                    ModelError::Timeout
                    | ModelError::RequestTimeout
                    | ModelError::ConnectionTimeout,
                ) => {
                    let deadline = {
                        let task = self.task_ref(task_id)?;
                        self.task_deadline_exceeded(task)
                    };
                    if deadline {
                        self.fail_task_timeout(task_id)?;
                    } else {
                        self.task_mut(task_id)?
                            .fail("ModelError", "model isteği zaman aşımına uğradı");
                    }
                    return Ok(());
                }
                Err(ModelError::ContextOverflow) => {
                    self.task_mut(task_id)?
                        .fail("InvalidDecision", "bağlam bütçesi aşıldı");
                    return Ok(());
                }
                Err(error) => {
                    self.task_mut(task_id)?
                        .fail("ModelError", error.to_string());
                    return Ok(());
                }
            };

            if self.stop_if_cancelled_or_timed_out(task_id, cancellation)? {
                return Ok(());
            }

            {
                let task = self.task_mut(task_id)?;
                task.model_turns += 1;
                task.model_calls += 1;
                if let Some(usage) = &response.usage {
                    task.last_prompt_tokens = Some(usage.prompt_tokens);
                    task.last_completion_tokens = Some(usage.completion_tokens);
                }
                task.reasoning_present |= response.has_reasoning();
                task.last_model_response = response
                    .visible_content()
                    .map(ToString::to_string)
                    .or_else(|| {
                        if response.tool_calls.is_empty() {
                            None
                        } else {
                            Some(format!("{} tool_call", response.tool_calls.len()))
                        }
                    });
                if !response.tool_calls.is_empty() {
                    let content = response.visible_content().unwrap_or("").to_string();
                    task.context
                        .push_assistant_tool_calls(content, response.tool_calls.clone());
                    task.reasoning_continuations = 0;
                } else if let Some(content) = response.visible_content() {
                    task.context.push_assistant(content);
                    if response.finish_reason.as_deref() != Some("length") {
                        task.reasoning_continuations = 0;
                    }
                }
            }

            let decision = classify_model_response(&response);
            {
                let task = self.task_mut(task_id)?;
                task.last_decision = Some(decision.kind_name().to_string());
                task.step_history.push(crate::task::StepRecord {
                    turn: task.model_turns,
                    decision: decision.kind_name().to_string(),
                    detail: decision.fingerprint(),
                });
            }

            if self.repeated_decision_exceeded(task_id, &decision)? {
                self.task_mut(task_id)?
                    .fail("InvalidDecision", "tekrarlanan aynı karar sınırı aşıldı");
                return Ok(());
            }

            match decision {
                ModelDecision::FinalAnswer { answer } => {
                    let task = self.task_mut(task_id)?;
                    task.final_answer = Some(answer);
                    task.completion_claim = true;
                    task.verified_success = false;
                    task.transition(TaskStatus::Completed)?;
                    return Ok(());
                }
                ModelDecision::ContinuePlanning { plan } => {
                    let task = self.task_mut(task_id)?;
                    task.transition(TaskStatus::Planning)?;
                    task.plan_history.push(plan);
                    task.context.push_user(PLAN_CONTINUE_PROMPT);
                    if task.model_turns >= task.max_turns {
                        task.fail("ContinuePlanning", "maksimum model turu aşıldı");
                        return Ok(());
                    }
                }
                ModelDecision::NeedsUserInput { question } => {
                    let task = self.task_mut(task_id)?;
                    task.user_question = Some(question);
                    task.transition(TaskStatus::NeedsUserInput)?;
                    return Ok(());
                }
                ModelDecision::ToolCallRequested => {
                    if let ToolHandle::Stop = self
                        .handle_tool_request(
                            task_id,
                            &response,
                            granted_permissions.clone(),
                            cancellation,
                        )
                        .await?
                    {
                        return Ok(());
                    }
                }
                ModelDecision::IncompleteReasoning | ModelDecision::TruncatedOutput => {
                    let truncated = matches!(decision, ModelDecision::TruncatedOutput);
                    let task = self.task_mut(task_id)?;
                    if task.reasoning_continuations >= 1 {
                        task.fail(
                            if truncated {
                                "TruncatedOutput"
                            } else {
                                "IncompleteReasoning"
                            },
                            if truncated {
                                "kesilmiş model çıktısı sonrası sınırlı devam tükendi"
                            } else {
                                "reasoning-only yanıt sonrası sınırlı devam tükendi"
                            },
                        );
                        return Ok(());
                    }
                    task.reasoning_continuations += 1;
                    task.context.push_user(if truncated {
                        TRUNCATED_CONTINUE_PROMPT
                    } else {
                        REASONING_CONTINUE_PROMPT
                    });
                    if task.model_turns >= task.max_turns {
                        task.fail(
                            if truncated {
                                "TruncatedOutput"
                            } else {
                                "IncompleteReasoning"
                            },
                            "maksimum model turu aşıldı",
                        );
                        return Ok(());
                    }
                }
                ModelDecision::InvalidDecision { reason } => {
                    self.task_mut(task_id)?.fail("InvalidDecision", reason);
                    return Ok(());
                }
                ModelDecision::ModelError { message } => {
                    self.task_mut(task_id)?.fail("ModelError", message);
                    return Ok(());
                }
            }
        }
    }

    fn inject_task_memory(&mut self, task_id: &str) -> Result<(), CoreError> {
        let goal = self.task_ref(task_id)?.goal.clone();
        let already = self
            .task_ref(task_id)?
            .context
            .messages()
            .iter()
            .any(|item| item.content.starts_with("MARATON bellek verisi"));
        if already {
            return Ok(());
        }
        let hits = self.with_memory(|reader| Ok(relevant_memory_hits(reader, &goal)))?;
        if let Some(message) = memory_data_message(&hits) {
            let task = self.task_mut(task_id)?;
            task.memory_hit_ids = hits.iter().map(|hit| hit.memory_id.clone()).collect();
            task.context.push_message(message);
            task.sync_context_messages();
        }
        Ok(())
    }

    fn record_task_experience(&self, task_id: &str) {
        let Some(task) = self.tasks.get(task_id) else {
            return;
        };
        if task.execution_results.is_empty() {
            return;
        }
        if !task.status.is_terminal() {
            return;
        }
        let tools: Vec<String> = task
            .execution_results
            .iter()
            .map(|item| item.tool_id.clone())
            .collect();
        let status = task.status;
        let verified_success = task.verified_success;
        let task_id_owned = task.id.clone();
        let final_answer = task.final_answer.clone();
        let error = task.error.clone();
        let _ = self.memory.with_writer(|engine| {
            if status == TaskStatus::Completed && verified_success {
                let _ = engine.record_experience_success(
                    &format!("görev {}", task_id_owned),
                    "agent_loop",
                    final_answer.as_deref().unwrap_or("verified_success"),
                    &format!("tools={}", tools.join(",")),
                    "agent_loop",
                );
            } else if status == TaskStatus::Completed {
                let _ = engine.record_experience_failure(maraton_memory::ExperienceFailure {
                    title: &format!("görev {}", task_id_owned),
                    error: "completion_claim doğrulanmadı",
                    tools_used: &tools,
                    cause: "unverified_completion",
                    attempted_solution: final_answer.as_deref().unwrap_or("completion_claim"),
                    outcome: "unverified",
                    lesson: "completion_claim verified_success değildir",
                    source: "agent_loop",
                });
            } else if status == TaskStatus::Failed {
                let _ = engine.record_experience_failure(maraton_memory::ExperienceFailure {
                    title: &format!("görev {}", task_id_owned),
                    error: error.as_deref().unwrap_or("failed"),
                    tools_used: &tools,
                    cause: "agent_loop",
                    attempted_solution: "model alternatif denedi",
                    outcome: "failed",
                    lesson: "hata modele geri verildi",
                    source: "agent_loop",
                });
            }
            Ok(())
        });
    }

    fn guard_loop(
        &mut self,
        task_id: &str,
        cancellation: &CancellationToken,
    ) -> Result<LoopStopOrContinue, CoreError> {
        let deadline = {
            let task = self.task_ref(task_id)?;
            self.task_deadline_exceeded(task)
        };
        {
            let task = self.task_mut(task_id)?;
            if task.cancelled || cancellation.is_cancelled() || task.cancel_token.is_cancelled() {
                task.cancel();
                return Ok(LoopStopOrContinue::Done);
            }
        }
        if deadline {
            self.fail_task_timeout(task_id)?;
            return Ok(LoopStopOrContinue::Done);
        }
        let task = self.task_mut(task_id)?;
        if task.model_turns >= task.max_turns {
            task.fail("ContinuePlanning", "maksimum model turu aşıldı");
            return Ok(LoopStopOrContinue::Done);
        }
        Ok(LoopStopOrContinue::Continue)
    }

    async fn call_task_model(
        &mut self,
        task_id: &str,
        granted_permissions: HashSet<String>,
        cancellation: &CancellationToken,
    ) -> Result<ChatResponse, ModelError> {
        if cancellation.is_cancelled() {
            return Err(ModelError::Cancelled);
        }
        let tools = if self.model.provider_status().tool_calling {
            self.model_tool_catalog(granted_permissions)
        } else {
            Vec::new()
        };
        let (timeout_ms, task_cancel) = {
            let task = self
                .tasks
                .get(task_id)
                .ok_or_else(|| ModelError::Invalid(format!("görev bulunamadı: {task_id}")))?;
            if task.cancel_token.is_cancelled() {
                return Err(ModelError::Cancelled);
            }
            let remaining_task_ms =
                remaining_ms(task.started_instant, self.agent_limits.task_timeout_ms);
            if remaining_task_ms == 0 {
                return Err(ModelError::RequestTimeout);
            }
            let timeout_ms = self
                .agent_limits
                .model_timeout_ms
                .min(remaining_task_ms)
                .max(1);
            (timeout_ms, task.cancel_token.clone())
        };
        self.with_timeouts(
            timeout_ms,
            cancellation,
            &task_cancel,
            self.model.verify_ready(cancellation),
        )
        .await?;
        self.with_timeouts(
            timeout_ms,
            cancellation,
            &task_cancel,
            self.ensure_server_context(cancellation),
        )
        .await?;

        let (messages, budget, actual_prompt_tokens, token_kind) = self
            .fit_task_request(task_id, &tools, timeout_ms, cancellation, &task_cancel)
            .await?;
        if messages.is_empty() {
            return Err(ModelError::Invalid("konuşma bağlamı boş".into()));
        }
        {
            if let Some(task) = self.tasks.get_mut(task_id) {
                if task.context.messages() != messages.as_slice() {
                    let mut next = maraton_model::ConversationContext::new(self.context_limit);
                    for message in &messages {
                        next.push_message(message.clone());
                    }
                    task.context = next;
                }
                task.last_request_message_tokens = budget.message_tokens;
                task.last_request_tool_tokens = budget.tool_tokens;
                task.last_output_reserve = budget.output_reserve;
                task.last_prompt_tokens_budget = actual_prompt_tokens;
                task.token_count_kind = token_kind;
                task.request_message_history.push(messages.clone());
            }
        }
        let request = ChatRequest {
            messages,
            model: {
                let name = self.model.provider_status().model;
                if name.is_empty() {
                    None
                } else {
                    Some(name)
                }
            },
            tools,
            tool_choice: Some(ToolChoice::Auto),
            temperature: None,
            max_tokens: Some(self.output_reserve as u32),
            timeout_ms,
            stream: false,
        };

        self.with_timeouts(
            timeout_ms,
            cancellation,
            &task_cancel,
            self.model.chat(&request, cancellation),
        )
        .await
    }

    async fn fit_task_request(
        &self,
        task_id: &str,
        tools: &[serde_json::Value],
        timeout_ms: u64,
        cancellation: &CancellationToken,
        task_cancel: &CancellationToken,
    ) -> Result<
        (
            Vec<maraton_model::ChatMessage>,
            maraton_model::RequestBudget,
            Option<usize>,
            String,
        ),
        ModelError,
    > {
        let mut context = self
            .tasks
            .get(task_id)
            .ok_or_else(|| ModelError::Invalid(format!("görev bulunamadı: {task_id}")))?
            .context
            .clone();
        context.clip_tool_outputs();
        for _ in 0..4 {
            let budget = measure_request_budget(
                context.messages(),
                tools,
                self.output_reserve,
                self.context_limit,
            );
            let request = ChatRequest {
                messages: context.messages().to_vec(),
                model: None,
                tools: tools.to_vec(),
                tool_choice: Some(ToolChoice::Auto),
                temperature: None,
                max_tokens: Some(self.output_reserve as u32),
                timeout_ms,
                stream: false,
            };
            let actual = self
                .with_timeouts(
                    timeout_ms,
                    cancellation,
                    task_cancel,
                    self.model.count_prompt_tokens(&request, cancellation),
                )
                .await?;
            let fits = if let Some(prompt_tokens) = actual {
                prompt_tokens
                    .saturating_add(self.output_reserve)
                    .saturating_add(CONTEXT_SAFETY_MARGIN)
                    <= self.context_limit
            } else {
                budget.fits()
            };
            if fits {
                let kind = if actual.is_some() {
                    TOKEN_SERVER_KIND.to_string()
                } else {
                    TOKEN_ESTIMATE_KIND.to_string()
                };
                return Ok((context.messages().to_vec(), budget, actual, kind));
            }
            let before = context.messages().len();
            context = DefaultHistoryCompactor.compact(&context)?;
            context.clip_tool_outputs();
            if context.messages().len() >= before {
                return Err(ModelError::ContextOverflow);
            }
        }
        Err(ModelError::ContextOverflow)
    }

    async fn with_timeouts<T>(
        &self,
        timeout_ms: u64,
        cancellation: &CancellationToken,
        task_cancel: &CancellationToken,
        future: impl std::future::Future<Output = Result<T, ModelError>>,
    ) -> Result<T, ModelError> {
        tokio::select! {
            biased;
            _ = cancellation.cancelled() => Err(ModelError::Cancelled),
            _ = task_cancel.cancelled() => Err(ModelError::Cancelled),
            result = tokio::time::timeout(Duration::from_millis(timeout_ms), future) => {
                match result {
                    Ok(inner) => inner,
                    Err(_) => Err(ModelError::Timeout),
                }
            }
        }
    }

    async fn resume_approved_tool(
        &mut self,
        task_id: &str,
        granted_permissions: HashSet<String>,
        cancellation: &CancellationToken,
    ) -> Result<(), CoreError> {
        let (approval_id, tool_id, call_id, arguments) = {
            let task = self.task_ref(task_id)?;
            match (
                task.granted_approval_id.clone(),
                task.pending_tool_id.clone(),
                task.pending_call_id.clone(),
                task.pending_arguments.clone(),
            ) {
                (Some(approval_id), Some(tool_id), Some(call_id), Some(arguments)) => {
                    (approval_id, tool_id, call_id, arguments)
                }
                _ => return Ok(()),
            }
        };
        let (exec_cancel, watcher) = self.watch_execution_cancel(task_id, cancellation)?;
        let result = self
            .gateway
            .invoke_call(
                InvokeRequest {
                    task_id: task_id.to_string(),
                    call_id: Some(call_id.clone()),
                    tool_id: tool_id.clone(),
                    arguments,
                    granted_permissions,
                    approval_id: Some(approval_id),
                    requested_risk_level: None,
                    raw_model_text: None,
                },
                &exec_cancel,
            )
            .await;
        watcher.abort();
        self.collect_task_command_evidence(&result)?;
        self.collect_task_browser_evidence(&result).await?;
        let message = result.tool_message();
        {
            let task = self.task_mut(task_id)?;
            task.used_call_ids.insert(call_id.clone());
            task.context
                .push_tool(&call_id, &tool_id, &clip_tool_context(&message));
            task.gateway_results.push(result.gateway.clone());
            task.execution_results.push(result);
            task.pending_approval_id = None;
            task.pending_tool_id = None;
            task.pending_call_id = None;
            task.pending_arguments = None;
            task.granted_approval_id = None;
            task.user_question = None;
        }
        Ok(())
    }

    async fn handle_tool_request(
        &mut self,
        task_id: &str,
        response: &ChatResponse,
        granted_permissions: HashSet<String>,
        cancellation: &CancellationToken,
    ) -> Result<ToolHandle, CoreError> {
        if self.stop_if_cancelled_or_timed_out(task_id, cancellation)? {
            return Ok(ToolHandle::Stop);
        }
        let visible = self.visible_tool_ids(granted_permissions.clone());
        for call in &response.tool_calls {
            if !visible.contains(&call.tool_id) {
                let task = self.task_mut(task_id)?;
                task.context.push_tool(
                    &call.call_id,
                    &call.tool_id,
                    &tool_error_payload(
                        &call.call_id,
                        &call.tool_id,
                        "denied",
                        "araç bu turda modele görünür katalogda yok",
                        false,
                    ),
                );
            }
        }
        let validated = match self.parse_model_tool_calls(response, granted_permissions.clone()) {
            Ok(calls) => calls,
            Err(error) => {
                self.feed_invalid_tool_calls(task_id, &response.tool_calls, &error.to_string())?;
                let task = self.task_mut(task_id)?;
                if task.model_turns >= task.max_turns {
                    task.fail("InvalidDecision", error.to_string());
                    return Ok(ToolHandle::Stop);
                }
                return Ok(ToolHandle::Continue);
            }
        };
        if validated.is_empty() {
            self.task_mut(task_id)?
                .fail("InvalidDecision", "geçerli araç çağrısı yok");
            return Ok(ToolHandle::Stop);
        }
        {
            let task = self.task_mut(task_id)?;
            task.tool_candidates = validated
                .iter()
                .map(|call| ToolCallCandidate {
                    call_id: call.call_id.clone(),
                    tool_id: call.tool_id.clone(),
                    arguments: call.arguments.clone(),
                })
                .collect();
            task.transition(TaskStatus::AwaitingToolExecution)?;
            task.verified_success = false;
            task.completion_claim = false;
        }

        let mut gateway_results = Vec::new();
        let mut execution_results = Vec::new();
        let mut denied_fingerprint = None;
        let mut tool_fingerprint = None;
        for call in &validated {
            if self.stop_if_cancelled_or_timed_out(task_id, cancellation)? {
                return Ok(ToolHandle::Stop);
            }
            if self
                .task_ref(task_id)?
                .used_call_ids
                .contains(&call.call_id)
            {
                let task = self.task_mut(task_id)?;
                task.context.push_tool(
                    &call.call_id,
                    &call.tool_id,
                    &clip_tool_context(&tool_error_payload(
                        &call.call_id,
                        &call.tool_id,
                        "failed",
                        "tool_call_id daha önce kullanıldı; yeni kimlik üret veya nihai cevap ver",
                        false,
                    )),
                );
                tool_fingerprint = Some(format!("reused-id:{}", call.call_id));
                continue;
            }
            let (exec_cancel, watcher) = self.watch_execution_cancel(task_id, cancellation)?;
            let granted_approval = self.task_ref(task_id)?.granted_approval_id.clone();
            let request = InvokeRequest {
                task_id: task_id.to_string(),
                call_id: Some(call.call_id.clone()),
                tool_id: call.tool_id.clone(),
                arguments: call.arguments.clone(),
                granted_permissions: granted_permissions.clone(),
                approval_id: granted_approval.clone(),
                requested_risk_level: None,
                raw_model_text: None,
            };
            let result = self.gateway.invoke_call(request, &exec_cancel).await;
            if result.gateway.decision == "requires_approval"
                || result.reason == "approval_required"
            {
                let approval = self
                    .gateway
                    .issue_approval(&call.tool_id, &call.arguments, 120)
                    .map_err(CoreError::Task)?;
                let task = self.task_mut(task_id)?;
                task.pending_approval_id = Some(approval.approval_id.clone());
                task.pending_tool_id = Some(call.tool_id.clone());
                task.pending_call_id = Some(call.call_id.clone());
                task.pending_arguments = Some(call.arguments.clone());
                task.granted_approval_id = None;
                task.user_question = Some(format!(
                    "Onay gerekli: araç={} approval_id={} argümanlar tam eşleşmelidir. Model onay üretemez.",
                    call.tool_id, approval.approval_id
                ));
                task.gateway_results.push(result.gateway.clone());
                task.execution_results.push(result);
                task.transition(TaskStatus::AwaitingApproval)?;
                return Ok(ToolHandle::Stop);
            }
            if granted_approval.is_some() {
                self.task_mut(task_id)?.granted_approval_id = None;
            }
            watcher.abort();
            self.collect_task_command_evidence(&result)?;
            self.collect_task_browser_evidence(&result).await?;
            gateway_results.push(result.gateway.clone());
            {
                let mut message = result.tool_message();
                if result.reason == "idempotent_replay" || result.idempotency_result == "replayed" {
                    message.push_str(
                        "\nBu sonuç önceki aynı çağrının tekrarıdır. Aynı araç ve argümanı tekrarlama. Elindeki sonucu değerlendir; görev bittiyse nihai cevap ver.",
                    );
                }
                let task = self.task_mut(task_id)?;
                task.used_call_ids.insert(call.call_id.clone());
                task.context
                    .push_tool(&call.call_id, &call.tool_id, &clip_tool_context(&message));
            }
            let denied = result.status == ExecutionStatus::Denied;
            let cancelled = result.status == ExecutionStatus::Cancelled;
            if denied {
                denied_fingerprint = Some(format!("denied:{}:{}", call.tool_id, call.arguments));
            }
            tool_fingerprint = Some(format!("tool:{}:{}", call.tool_id, call.arguments));
            execution_results.push(result);
            if cancelled {
                let user_cancelled = cancellation.is_cancelled()
                    || self.task_ref(task_id)?.cancelled
                    || self.task_ref(task_id)?.cancel_token.is_cancelled();
                let deadline = {
                    let task = self.task_ref(task_id)?;
                    self.task_deadline_exceeded(task)
                };
                {
                    let task = self.task_mut(task_id)?;
                    task.gateway_results.extend(gateway_results);
                    task.execution_results.extend(execution_results);
                    if user_cancelled {
                        task.cancel();
                        return Ok(ToolHandle::Stop);
                    }
                }
                if deadline {
                    self.fail_task_timeout(task_id)?;
                } else {
                    self.task_mut(task_id)?.cancel();
                }
                return Ok(ToolHandle::Stop);
            }
            if self.stop_if_cancelled_or_timed_out(task_id, cancellation)? {
                let task = self.task_mut(task_id)?;
                task.gateway_results.extend(gateway_results);
                task.execution_results.extend(execution_results);
                return Ok(ToolHandle::Stop);
            }
        }

        {
            let max_repeated = self.agent_limits.max_repeated_decisions;
            let task = self.task_mut(task_id)?;
            if let Some(fingerprint) = denied_fingerprint {
                if task.last_fingerprint.as_deref() == Some(fingerprint.as_str()) {
                    task.repeated_decisions += 1;
                } else {
                    task.repeated_decisions = 1;
                    task.last_fingerprint = Some(fingerprint);
                }
                if task.repeated_decisions > max_repeated {
                    task.gateway_results.extend(gateway_results);
                    task.execution_results.extend(execution_results);
                    task.fail(
                        "ToolCallRequested",
                        "aynı reddedilen işlem tekrar sınırı aşıldı",
                    );
                    return Ok(ToolHandle::Stop);
                }
            }
            if let Some(fingerprint) = tool_fingerprint {
                if task.last_tool_fingerprint.as_deref() == Some(fingerprint.as_str()) {
                    task.repeated_tool_calls += 1;
                } else {
                    task.repeated_tool_calls = 1;
                    task.last_tool_fingerprint = Some(fingerprint);
                }
                if task.repeated_tool_calls > max_repeated {
                    task.gateway_results.extend(gateway_results);
                    task.execution_results.extend(execution_results);
                    task.fail(
                        "ToolCallRequested",
                        "aynı araç çağrısı tekrar sınırı aşıldı",
                    );
                    return Ok(ToolHandle::Stop);
                }
            }
            task.gateway_results.extend(gateway_results);
            task.execution_results.extend(execution_results);
            task.verified_success = false;
            task.transition(TaskStatus::Running)?;
        }
        if self.stop_if_cancelled_or_timed_out(task_id, cancellation)? {
            return Ok(ToolHandle::Stop);
        }
        Ok(ToolHandle::Continue)
    }

    fn feed_invalid_tool_calls(
        &mut self,
        task_id: &str,
        calls: &[ToolCallRequest],
        reason: &str,
    ) -> Result<(), CoreError> {
        let task = self.task_mut(task_id)?;
        if calls.is_empty() {
            task.context.push_user(format!(
                "Araç çağrısı geçersiz: {reason}. İşlem yürütülmedi."
            ));
            return Ok(());
        }
        for call in calls {
            task.context.push_tool(
                &call.call_id,
                &call.tool_id,
                &clip_tool_context(&tool_error_payload(
                    &call.call_id,
                    &call.tool_id,
                    "failed",
                    reason,
                    false,
                )),
            );
        }
        Ok(())
    }

    fn watch_execution_cancel(
        &self,
        task_id: &str,
        cancellation: &CancellationToken,
    ) -> Result<(ExecutionCancel, tokio::task::JoinHandle<()>), CoreError> {
        let task = self.task_ref(task_id)?;
        let exec = MaratonCore::bind_execution_cancel(cancellation, &task.cancel_token);
        let watch = exec.clone();
        let request = cancellation.clone();
        let task_cancel = task.cancel_token.clone();
        let remaining =
            remaining_ms(task.started_instant, self.agent_limits.task_timeout_ms).max(1);
        let handle = tokio::spawn(async move {
            tokio::select! {
                _ = request.cancelled() => watch.cancel(),
                _ = task_cancel.cancelled() => watch.cancel(),
                _ = tokio::time::sleep(Duration::from_millis(remaining)) => watch.cancel(),
            }
        });
        Ok((exec, handle))
    }

    fn fail_task_timeout(&mut self, task_id: &str) -> Result<(), CoreError> {
        let task = self.task_mut(task_id)?;
        task.cancel_token.cancel();
        task.fail("ModelError", "görev zaman aşımına uğradı");
        Ok(())
    }

    fn stop_if_cancelled_or_timed_out(
        &mut self,
        task_id: &str,
        cancellation: &CancellationToken,
    ) -> Result<bool, CoreError> {
        let deadline = {
            let task = self.task_ref(task_id)?;
            self.task_deadline_exceeded(task)
        };
        let cancelled = {
            let task = self.task_ref(task_id)?;
            task.cancelled || cancellation.is_cancelled() || task.cancel_token.is_cancelled()
        };
        if cancelled {
            self.task_mut(task_id)?.cancel();
            return Ok(true);
        }
        if deadline {
            self.fail_task_timeout(task_id)?;
            return Ok(true);
        }
        Ok(false)
    }

    fn apply_verification(&mut self, task_id: &str) {
        let Some(task) = self.tasks.get(task_id) else {
            return;
        };
        let rules = task.verification_rules.clone();
        let mut collect_error = None;
        if rules.iter().any(|rule| {
            matches!(
                rule,
                maraton_verification::VerificationRule::GuiState { .. }
            )
        }) {
            if let Err(error) = self.verifier.collect_gui(task_id) {
                collect_error = Some(error);
            }
        }
        let request = maraton_verification::VerificationRequest {
            task_id: task.id.clone(),
            expected_result: task.goal.clone(),
            actual_result: task.final_answer.clone().unwrap_or_default(),
            evidence_ids: Vec::new(),
            rules,
        };
        let mut result = self.verifier.verify(&request);
        if let Some(error) = collect_error {
            let status = match error {
                maraton_verification::VerificationError::NotImplemented => {
                    maraton_verification::VerificationStatus::NotImplemented
                }
                maraton_verification::VerificationError::Io(_)
                | maraton_verification::VerificationError::Storage(_) => {
                    maraton_verification::VerificationStatus::Error
                }
                _ => maraton_verification::VerificationStatus::Failed,
            };
            let reason = match error {
                maraton_verification::VerificationError::NotImplemented => {
                    if maraton_verification::gui_session_available() {
                        "GUI collector: GUI collector kullanılamıyor; canlı gözlem alınamadı"
                            .to_string()
                    } else {
                        "GUI collector: GUI oturumu yok; canlı collector çalışmadı".to_string()
                    }
                }
                other => format!("GUI collector: {other}"),
            };
            result = maraton_verification::VerificationResult::new(status, reason, Vec::new());
            result.verified_success = false;
        }
        if let Some(task) = self.tasks.get_mut(task_id) {
            task.verification_status = Some(result.status);
            task.verification_reason = Some(result.reason);
            task.verified_success = result.status
                == maraton_verification::VerificationStatus::Verified
                && result.verified_success;
        }
    }

    fn task_deadline_exceeded(&self, task: &Task) -> bool {
        task.started_instant.is_some_and(|started| {
            started.elapsed() >= Duration::from_millis(self.agent_limits.task_timeout_ms)
        })
    }

    fn repeated_decision_exceeded(
        &mut self,
        task_id: &str,
        decision: &ModelDecision,
    ) -> Result<bool, CoreError> {
        let max_repeated = self.agent_limits.max_repeated_decisions;
        let task = self.task_mut(task_id)?;
        let fingerprint = decision.fingerprint();
        if task.last_fingerprint.as_deref() == Some(fingerprint.as_str()) {
            task.repeated_decisions += 1;
        } else {
            task.repeated_decisions = 1;
            task.last_fingerprint = Some(fingerprint);
        }
        Ok(matches!(decision, ModelDecision::ContinuePlanning { .. })
            && task.repeated_decisions >= max_repeated)
    }

    fn task_ref(&self, task_id: &str) -> Result<&Task, CoreError> {
        self.tasks
            .get(task_id)
            .ok_or_else(|| CoreError::Task(format!("görev bulunamadı: {task_id}")))
    }

    fn task_mut(&mut self, task_id: &str) -> Result<&mut Task, CoreError> {
        self.tasks
            .get_mut(task_id)
            .ok_or_else(|| CoreError::Task(format!("görev bulunamadı: {task_id}")))
    }
}

fn tool_error_payload(
    call_id: &str,
    tool_id: &str,
    status: &str,
    reason: &str,
    execution_performed: bool,
) -> String {
    json!({
        "call_id": call_id,
        "tool_id": tool_id,
        "status": status,
        "reason": reason,
        "execution_performed": execution_performed,
        "handler_invoked": false,
    })
    .to_string()
}

enum LoopStopOrContinue {
    Continue,
    Done,
}

enum ToolHandle {
    Continue,
    Stop,
}

fn remaining_ms(started: Option<Instant>, timeout_ms: u64) -> u64 {
    let Some(started) = started else {
        return timeout_ms;
    };
    let elapsed = started.elapsed().as_millis() as u64;
    timeout_ms.saturating_sub(elapsed)
}
