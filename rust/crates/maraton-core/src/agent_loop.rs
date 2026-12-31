use crate::decision::{classify_model_response, ModelDecision};
use crate::error::CoreError;
use crate::task::{Task, TaskStatus, ToolCallCandidate};
use crate::MaratonCore;
use maraton_model::{CancellationToken, ChatRequest, ChatResponse, ModelError, ToolChoice};
use maraton_tools::{ExecutionCancel, ExecutionStatus, InvokeRequest};
use std::collections::HashSet;
use std::time::{Duration, Instant};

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
                    let task = self.task_mut(task_id)?;
                    if deadline {
                        task.fail("ModelError", "görev zaman aşımına uğradı");
                    } else {
                        task.fail("ModelError", "model isteği zaman aşımına uğradı");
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

            {
                let task = self.task_mut(task_id)?;
                task.model_turns += 1;
                task.last_model_response = response.content.clone().or_else(|| {
                    if response.tool_calls.is_empty() {
                        None
                    } else {
                        Some(format!("{} tool_call", response.tool_calls.len()))
                    }
                });
                if let Some(content) = response
                    .content
                    .as_deref()
                    .map(str::trim)
                    .filter(|text| !text.is_empty())
                {
                    task.context.push_assistant(content);
                } else if !response.tool_calls.is_empty() {
                    task.context
                        .push_assistant("model yapılandırılmış araç çağrısı istedi");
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

    fn guard_loop(
        &mut self,
        task_id: &str,
        cancellation: &CancellationToken,
    ) -> Result<LoopStopOrContinue, CoreError> {
        let deadline = {
            let task = self.task_ref(task_id)?;
            self.task_deadline_exceeded(task)
        };
        let task = self.task_mut(task_id)?;
        if task.cancelled || cancellation.is_cancelled() || task.cancel_token.is_cancelled() {
            task.cancel();
            return Ok(LoopStopOrContinue::Done);
        }
        if deadline {
            task.fail("ModelError", "görev zaman aşımına uğradı");
            return Ok(LoopStopOrContinue::Done);
        }
        if task.model_turns >= task.max_turns {
            task.fail("ContinuePlanning", "maksimum model turu aşıldı");
            return Ok(LoopStopOrContinue::Done);
        }
        Ok(LoopStopOrContinue::Continue)
    }

    async fn call_task_model(
        &self,
        task_id: &str,
        granted_permissions: HashSet<String>,
        cancellation: &CancellationToken,
    ) -> Result<ChatResponse, ModelError> {
        let task = self
            .tasks
            .get(task_id)
            .ok_or_else(|| ModelError::Invalid(format!("görev bulunamadı: {task_id}")))?;
        if cancellation.is_cancelled() || task.cancel_token.is_cancelled() {
            return Err(ModelError::Cancelled);
        }
        let prepared = task.context.ensure_budget(None)?;
        if prepared.messages().is_empty() {
            return Err(ModelError::Invalid("konuşma bağlamı boş".into()));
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
            tool_choice: Some(ToolChoice::Auto),
            temperature: None,
            max_tokens: None,
            timeout_ms,
            stream: false,
        };
        let task_cancel = task.cancel_token.clone();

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
            self.model.chat(&request, cancellation),
        )
        .await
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

    async fn handle_tool_request(
        &mut self,
        task_id: &str,
        response: &ChatResponse,
        granted_permissions: HashSet<String>,
        cancellation: &CancellationToken,
    ) -> Result<ToolHandle, CoreError> {
        if cancellation.is_cancelled()
            || self.task_ref(task_id)?.cancelled
            || self.task_ref(task_id)?.cancel_token.is_cancelled()
        {
            self.task_mut(task_id)?.cancel();
            return Ok(ToolHandle::Stop);
        }
        let validated = match self.parse_model_tool_calls(response, granted_permissions.clone()) {
            Ok(calls) => calls,
            Err(error) => {
                self.task_mut(task_id)?
                    .fail("InvalidDecision", error.to_string());
                return Ok(ToolHandle::Stop);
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
        for call in &validated {
            if cancellation.is_cancelled()
                || self.task_ref(task_id)?.cancelled
                || self.task_ref(task_id)?.cancel_token.is_cancelled()
            {
                self.task_mut(task_id)?.cancel();
                return Ok(ToolHandle::Stop);
            }
            let (exec_cancel, watcher) = self.watch_execution_cancel(task_id, cancellation)?;
            let request = InvokeRequest {
                task_id: task_id.to_string(),
                call_id: Some(call.call_id.clone()),
                tool_id: call.tool_id.clone(),
                arguments: call.arguments.clone(),
                granted_permissions: granted_permissions.clone(),
                approval_id: None,
                requested_risk_level: None,
                raw_model_text: None,
            };
            let result = self.gateway.invoke_call(request, &exec_cancel).await;
            watcher.abort();
            gateway_results.push(result.gateway.clone());
            {
                let task = self.task_mut(task_id)?;
                task.context
                    .push_tool(&call.call_id, &call.tool_id, &result.tool_message());
            }
            let denied = result.status == ExecutionStatus::Denied;
            let cancelled = result.status == ExecutionStatus::Cancelled;
            execution_results.push(result);
            if cancelled {
                let task = self.task_mut(task_id)?;
                task.gateway_results = gateway_results;
                task.execution_results = execution_results;
                task.cancel();
                return Ok(ToolHandle::Stop);
            }
            if denied {
                let reasons = gateway_results
                    .iter()
                    .map(|item| item.reason.clone())
                    .collect::<Vec<_>>()
                    .join(", ");
                let task = self.task_mut(task_id)?;
                task.gateway_results = gateway_results;
                task.execution_results = execution_results;
                task.fail(
                    "ToolCallRequested",
                    format!("araç çağrısı reddedildi: {reasons}"),
                );
                return Ok(ToolHandle::Stop);
            }
        }

        {
            let task = self.task_mut(task_id)?;
            task.gateway_results = gateway_results;
            task.execution_results = execution_results;
            task.verified_success = false;
            task.transition(TaskStatus::Running)?;
        }
        Ok(ToolHandle::Continue)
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
        let handle = tokio::spawn(async move {
            tokio::select! {
                _ = request.cancelled() => watch.cancel(),
                _ = task_cancel.cancelled() => watch.cancel(),
            }
        });
        Ok((exec, handle))
    }

    fn apply_verification(&mut self, task_id: &str) {
        let Some(task) = self.tasks.get(task_id) else {
            return;
        };
        let request = maraton_verification::VerificationRequest {
            task_id: task.id.clone(),
            expected_result: task.goal.clone(),
            actual_result: task.final_answer.clone().unwrap_or_default(),
            evidence_ids: Vec::new(),
            rules: task.verification_rules.clone(),
        };
        let result = self.verifier.verify(&request);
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
