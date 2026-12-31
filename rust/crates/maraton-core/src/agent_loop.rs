use crate::decision::{classify_model_response, ModelDecision};
use crate::error::CoreError;
use crate::task::{Task, TaskStatus, ToolCallCandidate};
use crate::MaratonCore;
use maraton_model::{CancellationToken, ChatRequest, ChatResponse, ModelError, ToolChoice};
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
        let mut task = self
            .tasks
            .remove(task_id)
            .ok_or_else(|| CoreError::Task(format!("görev bulunamadı: {task_id}")))?;
        let outcome = self
            .drive_task(&mut task, granted_permissions, cancellation)
            .await;
        task.sync_context_messages();
        if task.completion_claim {
            self.apply_verification(&mut task);
        } else {
            task.verified_success = false;
        }
        self.tasks.insert(task_id.to_string(), task.clone());
        outcome?;
        Ok(task)
    }

    async fn drive_task(
        &mut self,
        task: &mut Task,
        granted_permissions: HashSet<String>,
        cancellation: &CancellationToken,
    ) -> Result<(), CoreError> {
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

        loop {
            if let LoopStopOrContinue::Done = self.guard_loop(task, cancellation) {
                return Ok(());
            }
            if task.status == TaskStatus::Planning {
                task.transition(TaskStatus::Running)?;
            }
            if task.status != TaskStatus::Running {
                task.transition(TaskStatus::Running)?;
            }

            let response = match self
                .call_task_model(task, granted_permissions.clone(), cancellation)
                .await
            {
                Ok(response) => response,
                Err(ModelError::Cancelled) => {
                    task.cancel();
                    return Ok(());
                }
                Err(
                    ModelError::Timeout
                    | ModelError::RequestTimeout
                    | ModelError::ConnectionTimeout,
                ) => {
                    if self.task_deadline_exceeded(task) {
                        task.fail("ModelError", "görev zaman aşımına uğradı");
                    } else {
                        task.fail("ModelError", "model isteği zaman aşımına uğradı");
                    }
                    return Ok(());
                }
                Err(ModelError::ContextOverflow) => {
                    task.fail("InvalidDecision", "bağlam bütçesi aşıldı");
                    return Ok(());
                }
                Err(error) => {
                    task.fail("ModelError", error.to_string());
                    return Ok(());
                }
            };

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

            let decision = classify_model_response(&response);
            task.last_decision = Some(decision.kind_name().to_string());
            task.step_history.push(crate::task::StepRecord {
                turn: task.model_turns,
                decision: decision.kind_name().to_string(),
                detail: decision.fingerprint(),
            });

            if self.repeated_decision_exceeded(task, &decision) {
                task.fail("InvalidDecision", "tekrarlanan aynı karar sınırı aşıldı");
                return Ok(());
            }

            match decision {
                ModelDecision::FinalAnswer { answer } => {
                    task.final_answer = Some(answer);
                    task.completion_claim = true;
                    task.verified_success = false;
                    task.transition(TaskStatus::Completed)?;
                    return Ok(());
                }
                ModelDecision::ContinuePlanning { plan } => {
                    task.transition(TaskStatus::Planning)?;
                    task.plan_history.push(plan);
                    if task.model_turns >= task.max_turns {
                        task.fail("ContinuePlanning", "maksimum model turu aşıldı");
                        return Ok(());
                    }
                }
                ModelDecision::NeedsUserInput { question } => {
                    task.user_question = Some(question);
                    task.transition(TaskStatus::NeedsUserInput)?;
                    return Ok(());
                }
                ModelDecision::ToolCallRequested => {
                    self.handle_tool_request(task, &response, granted_permissions.clone())?;
                    return Ok(());
                }
                ModelDecision::InvalidDecision { reason } => {
                    task.fail("InvalidDecision", reason);
                    return Ok(());
                }
                ModelDecision::ModelError { message } => {
                    task.fail("ModelError", message);
                    return Ok(());
                }
            }
        }
    }

    fn guard_loop(&self, task: &mut Task, cancellation: &CancellationToken) -> LoopStopOrContinue {
        if task.cancelled || cancellation.is_cancelled() || task.cancel_token.is_cancelled() {
            task.cancel();
            return LoopStopOrContinue::Done;
        }
        if self.task_deadline_exceeded(task) {
            task.fail("ModelError", "görev zaman aşımına uğradı");
            return LoopStopOrContinue::Done;
        }
        if task.model_turns >= task.max_turns {
            task.fail("ContinuePlanning", "maksimum model turu aşıldı");
            return LoopStopOrContinue::Done;
        }
        LoopStopOrContinue::Continue
    }

    async fn call_task_model(
        &self,
        task: &Task,
        granted_permissions: HashSet<String>,
        cancellation: &CancellationToken,
    ) -> Result<ChatResponse, ModelError> {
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

        self.with_timeouts(
            timeout_ms,
            cancellation,
            &task.cancel_token,
            self.model.verify_ready(cancellation),
        )
        .await?;

        self.with_timeouts(
            timeout_ms,
            cancellation,
            &task.cancel_token,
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

    fn handle_tool_request(
        &mut self,
        task: &mut Task,
        response: &ChatResponse,
        granted_permissions: HashSet<String>,
    ) -> Result<(), CoreError> {
        if self.execution_enabled() {
            task.fail("ToolCallRequested", "araç yürütme bu fazda kapalıdır");
            return Ok(());
        }
        let validated = match self.parse_model_tool_calls(response, granted_permissions.clone()) {
            Ok(calls) => calls,
            Err(error) => {
                task.fail("InvalidDecision", error.to_string());
                return Ok(());
            }
        };
        if validated.is_empty() {
            task.fail("InvalidDecision", "geçerli araç çağrısı yok");
            return Ok(());
        }
        task.tool_candidates = validated
            .iter()
            .map(|call| ToolCallCandidate {
                call_id: call.call_id.clone(),
                tool_id: call.tool_id.clone(),
                arguments: call.arguments.clone(),
            })
            .collect();
        let results = self.prepare_validated_calls(&validated, granted_permissions);
        if results.iter().any(|item| item.execution_performed) {
            task.gateway_results = results;
            task.fail("ToolCallRequested", "araç yürütmesi bu fazda yasaktır");
            return Ok(());
        }
        task.gateway_results = results.clone();
        let all_prepared = results.iter().all(|item| item.status == "prepared");
        if !all_prepared {
            let reasons = results
                .iter()
                .map(|item| item.reason.clone())
                .collect::<Vec<_>>()
                .join(", ");
            task.fail(
                "ToolCallRequested",
                format!("araç çağrısı reddedildi: {reasons}"),
            );
            return Ok(());
        }
        task.transition(TaskStatus::AwaitingToolExecution)?;
        task.verified_success = false;
        task.completion_claim = false;
        Ok(())
    }

    fn apply_verification(&mut self, task: &mut Task) {
        let request = maraton_verification::VerificationRequest {
            task_id: task.id.clone(),
            expected_result: task.goal.clone(),
            actual_result: task.final_answer.clone().unwrap_or_default(),
            evidence_ids: Vec::new(),
            rules: task.verification_rules.clone(),
        };
        let result = self.verifier.verify(&request);
        task.verification_status = Some(result.status);
        task.verification_reason = Some(result.reason);
        task.verified_success = result.status == maraton_verification::VerificationStatus::Verified
            && result.verified_success;
    }

    fn task_deadline_exceeded(&self, task: &Task) -> bool {
        task.started_instant.is_some_and(|started| {
            started.elapsed() >= Duration::from_millis(self.agent_limits.task_timeout_ms)
        })
    }

    fn repeated_decision_exceeded(&self, task: &mut Task, decision: &ModelDecision) -> bool {
        let fingerprint = decision.fingerprint();
        if task.last_fingerprint.as_deref() == Some(fingerprint.as_str()) {
            task.repeated_decisions += 1;
        } else {
            task.repeated_decisions = 1;
            task.last_fingerprint = Some(fingerprint);
        }
        matches!(decision, ModelDecision::ContinuePlanning { .. })
            && task.repeated_decisions >= self.agent_limits.max_repeated_decisions
    }
}

enum LoopStopOrContinue {
    Continue,
    Done,
}

fn remaining_ms(started: Option<Instant>, timeout_ms: u64) -> u64 {
    let Some(started) = started else {
        return timeout_ms;
    };
    let elapsed = started.elapsed().as_millis() as u64;
    timeout_ms.saturating_sub(elapsed)
}
