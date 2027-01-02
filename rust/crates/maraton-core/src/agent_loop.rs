use crate::decision::{classify_model_response, ModelDecision};
use crate::error::CoreError;
use crate::memory_ctx::{memory_data_message, relevant_memory_hits};
use crate::task::{Task, TaskStatus, ToolCallCandidate};
use crate::MaratonCore;
use maraton_model::{
    clip_tool_context, compact_history_keep, measure_request_budget, CancellationToken,
    ChatRequest, ChatResponse, ModelError, ToolCallRequest, ToolChoice, CONTEXT_SAFETY_MARGIN,
    TOKEN_ESTIMATE_KIND, TOKEN_SERVER_KIND, TOOL_CONTEXT_CHAR_LIMIT,
};
use maraton_tools::{ExecutionCancel, ExecutionStatus, InvokeRequest};
use serde_json::json;
use std::collections::HashSet;
use std::time::{Duration, Instant};

const MIN_TOOL_CONTEXT_CHAR_LIMIT: usize = 1600;

fn clip_memory_title(prefix: &str, goal: &str) -> String {
    let mut title = format!("{prefix}{goal}");
    if title.len() > 180 {
        let mut end = 180;
        while end > 0 && !title.is_char_boundary(end) {
            end -= 1;
        }
        title.truncate(end);
    }
    title
}

const REASONING_CONTINUE_PROMPT: &str = "İç düşünce nihai cevap değildir. kullanıcıya sorma; onay bekleme; başlık ve içerik yaz. durum sözcüğünü değiştirme. Aynı dosyayı tekrar okuma; kanıt varsa yeni araç çağırma; soruya cevap ver; nihai cevap ver. Bellek özeti ve tool.list kanıt değildir. İçerik istendiyse ve içerik okunmadıysa ilgili aracı çağır. yapılmayan işlemi sayma; gizleme başlatma; gizleme işlemi başlatıldığını söyleme. memory.conflicts tekrarlama; her iki kaydın başlığını ve tam içeriğini söyle. kayıt yazma denirse dry_run=false çağırma. dry_run=false istendiyse önce dry_run=true çağırma.";
const TRUNCATED_CONTINUE_PROMPT: &str = "Kesilmiş metin nihai cevap değildir. kullanıcıya sorma; onay bekleme; başlık ve içerik yaz. durum sözcüğünü değiştirme. Aynı dosyayı tekrar okuma; kanıt varsa yeni araç çağırma; soruya cevap ver; nihai cevap ver. Bellek özeti ve tool.list kanıt değildir. İçerik istendiyse ve içerik okunmadıysa ilgili aracı çağır. yapılmayan işlemi sayma; gizleme başlatma; gizleme işlemi başlatıldığını söyleme. memory.conflicts tekrarlama; her iki kaydın başlığını ve tam içeriğini söyle. kayıt yazma denirse dry_run=false çağırma. dry_run=false istendiyse önce dry_run=true çağırma.";
const PLAN_CONTINUE_PROMPT: &str = "Plan kaydedildi. Aynı planı tekrarlama. Uygun araç varsa yapılandırılmış tool_calls ile ilk adımı uygula. Araç yoksa kısa nihai cevap veya needs_user_input ver.";
const NEEDS_USER_RECOVER_PROMPT: &str = "Araç sonucu zaten var. kullanıcıya sorma; onay bekleme; okunan içeriği söyle; nihai cevap ver. yapılmayan işlemi sayma.";
const REPEAT_RECOVER_PROMPT: &str = "Aynı araç ve aynı parametre tekrarlandı. Önceki sonuç zaten bağlamda. Aynı çağrıyı tekrarlama; aynı dosyayı tekrar okuma; belge kanıtıyla soruya cevap ver; nihai cevap ver. memory.conflicts tekrarlama; her iki kaydın başlığını ve tam içeriğini söyle. onay bekleme; onay bekleniyor deme; yapılmayan işlemi sayma; gizleme işlemi başlatıldığını söyleme.";
const INVALID_DECISION_RECOVER_PROMPT: &str = "Önceki model kararı geçersiz";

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
                } else if response.finish_reason.as_deref() == Some("length") {
                    if let Some(reasoning) = response.reasoning_content.as_deref() {
                        let excerpt: String = reasoning.chars().take(1200).collect();
                        task.context.push_assistant(format!(
                            "[kesik iç düşünce; nihai cevap değil]\n{excerpt}"
                        ));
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
                    {
                        let task = self.task_mut(task_id)?;
                        task.final_answer = Some(answer.clone());
                        task.completion_claim = true;
                        task.verified_success = false;
                    }
                    let offer_repair = {
                        let task = self.task_ref(task_id)?;
                        !task.verification_rules.is_empty()
                            && task.verification_repair_offered < 1
                            && task.model_turns < task.max_turns
                    };
                    if offer_repair {
                        self.apply_verification(task_id);
                        let repair = {
                            let task = self.task_ref(task_id)?;
                            !task.verified_success
                                && matches!(
                                    task.verification_status,
                                    Some(
                                        maraton_verification::VerificationStatus::Failed
                                            | maraton_verification::VerificationStatus::InsufficientEvidence
                                    )
                                )
                        };
                        if repair {
                            let reason = self
                                .task_ref(task_id)?
                                .verification_reason
                                .clone()
                                .unwrap_or_else(|| "bağımsız doğrulama başarısız".into());
                            let task = self.task_mut(task_id)?;
                            task.verification_repair_offered += 1;
                            task.completion_claim = false;
                            task.final_answer = None;
                            task.verified_success = false;
                            task.context.push_user(format!(
                                "Bağımsız Verification başarısız: {reason}. Model iddiası kanıt değildir. Kanıtı düzeltmek için gerekli aracı çağır; sonra kısa nihai cevap ver."
                            ));
                            continue;
                        }
                    }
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
                        let last = task
                            .last_decision
                            .clone()
                            .unwrap_or_else(|| "ContinuePlanning".into());
                        task.fail(
                            "ContinuePlanning",
                            format!("maksimum model turu aşıldı; son karar={last}"),
                        );
                        return Ok(());
                    }
                }
                ModelDecision::NeedsUserInput { question } => {
                    let recover = {
                        let task = self.task_ref(task_id)?;
                        task.needs_user_recoveries == 0
                            && task
                                .execution_results
                                .iter()
                                .any(|item| item.status == ExecutionStatus::Succeeded)
                    };
                    if recover {
                        let task = self.task_mut(task_id)?;
                        task.needs_user_recoveries = 1;
                        task.context.push_user(NEEDS_USER_RECOVER_PROMPT);
                        if task.model_turns >= task.max_turns {
                            task.fail(
                                "NeedsUserInput",
                                "maksimum model turu aşıldı; son karar=NeedsUserInput",
                            );
                            return Ok(());
                        }
                        continue;
                    }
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
                    let continuation_limit = 3;
                    if task.reasoning_continuations >= continuation_limit {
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
                    if truncated {
                        task.output_budget_boost = true;
                    }
                    task.suppress_thinking_next = true;
                    task.context.push_user(if truncated {
                        TRUNCATED_CONTINUE_PROMPT
                    } else {
                        REASONING_CONTINUE_PROMPT
                    });
                    if task.repeat_recovery_offered {
                        task.repeat_recovery_grace = true;
                        task.context.push_user(REPEAT_RECOVER_PROMPT);
                    }
                    if task.model_turns >= task.max_turns {
                        task.fail(
                            if truncated {
                                "TruncatedOutput"
                            } else {
                                "IncompleteReasoning"
                            },
                            format!(
                                "maksimum model turu aşıldı; son karar={}",
                                if truncated {
                                    "TruncatedOutput"
                                } else {
                                    "IncompleteReasoning"
                                }
                            ),
                        );
                        return Ok(());
                    }
                }
                ModelDecision::InvalidDecision { reason } => {
                    let task = self.task_mut(task_id)?;
                    if task.invalid_decision_recoveries >= 1 {
                        task.fail("InvalidDecision", reason);
                        return Ok(());
                    }
                    task.invalid_decision_recoveries += 1;
                    task.context.push_user(format!(
                        "{INVALID_DECISION_RECOVER_PROMPT}: {reason}. Geçerli JSON kararı, yapılandırılmış tool_calls veya kısa nihai cevap üret."
                    ));
                    if task.model_turns >= task.max_turns {
                        task.fail(
                            "InvalidDecision",
                            format!("maksimum model turu aşıldı; son karar=InvalidDecision"),
                        );
                        return Ok(());
                    }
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

    fn record_in_task_tool_failure(&self, task_id: &str, result: &maraton_tools::ExecutionResult) {
        let Ok(task) = self.task_ref(task_id) else {
            return;
        };
        let goal = task.goal.clone();
        let error = result
            .error
            .clone()
            .unwrap_or_else(|| result.reason.clone());
        let tools = [result.tool_id.clone()];
        let _ = self.memory.with_writer(|engine| {
            engine.record_experience_failure(maraton_memory::ExperienceFailure {
                title: &clip_memory_title("aday deneyim: ", &goal),
                error: &error,
                tools_used: &tools,
                cause: result.error.as_deref().unwrap_or("tool_failure"),
                attempted_solution: "görev içi araç hatası kaydedildi",
                outcome: "failed",
                lesson: "başarısız araç sonucu görev bitmeden deneyime yazılır",
                source: "agent_loop",
            })
        });
    }

    fn record_task_experience(&self, task_id: &str) {
        let Some(task) = self.tasks.get(task_id) else {
            return;
        };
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
        let goal = task.goal.clone();
        let final_answer = task.final_answer.clone();
        let error = task.error.clone();
        let tool_errors: Vec<String> = task
            .execution_results
            .iter()
            .filter_map(|item| item.error.clone())
            .collect();
        let verification_status = task
            .verification_status
            .map(|item| format!("{item:?}"))
            .unwrap_or_else(|| "none".into());
        let _ = self.memory.with_writer(|engine| {
            if status == TaskStatus::Completed && verified_success {
                let evidence = format!(
                    "goal={goal}; verification={verification_status}; answer={}",
                    final_answer.as_deref().unwrap_or("verified_success")
                );
                if let Ok(record) = engine.record_experience_success(
                    &clip_memory_title("doğrulanmış görev: ", &goal),
                    "agent_loop",
                    &evidence,
                    &format!("task_id={task_id_owned}; tools={}", tools.join(",")),
                    "agent_loop",
                ) {
                    let mut metadata = record.metadata.clone();
                    if let Some(map) = metadata.as_object_mut() {
                        map.insert("verified_success".into(), serde_json::json!(true));
                        map.insert("experience_status".into(), serde_json::json!("verified"));
                        map.insert(
                            "verification_status".into(),
                            serde_json::json!(verification_status),
                        );
                        map.insert("goal".into(), serde_json::json!(goal));
                    }
                    let _ = engine.update_memory(maraton_memory::UpdateMemory {
                        memory_id: &record.memory_id,
                        title: None,
                        content: None,
                        tags: None,
                        source: None,
                        confidence: Some(0.9),
                        importance: None,
                        metadata: Some(&metadata),
                        status: None,
                    });
                }
            } else if status == TaskStatus::Completed {
                let _ = engine.record_experience_failure(maraton_memory::ExperienceFailure {
                    title: &clip_memory_title("aday deneyim: ", &goal),
                    error: "completion_claim doğrulanmadı",
                    tools_used: &tools,
                    cause: "unverified_completion",
                    attempted_solution: final_answer.as_deref().unwrap_or("completion_claim"),
                    outcome: "unverified",
                    lesson: "completion_claim verified_success değildir",
                    source: "agent_loop",
                });
            } else if status == TaskStatus::Failed || status == TaskStatus::Cancelled {
                let detail = if tool_errors.is_empty() {
                    error.clone().unwrap_or_else(|| format!("{status:?}"))
                } else {
                    format!(
                        "{}; tools={}",
                        error.as_deref().unwrap_or("failed"),
                        tool_errors.join(" | ")
                    )
                };
                let _ = engine.record_experience_failure(maraton_memory::ExperienceFailure {
                    title: &clip_memory_title("aday deneyim: ", &goal),
                    error: &detail,
                    tools_used: &tools,
                    cause: "agent_loop",
                    attempted_solution: "model alternatif denedi",
                    outcome: "failed",
                    lesson: "hata modele geri verildi; kayıt doğrulanmış gerçek değildir",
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
            let last = task
                .last_decision
                .clone()
                .unwrap_or_else(|| "unknown".into());
            task.fail(
                "ContinuePlanning",
                format!("maksimum model turu aşıldı; son karar={last}"),
            );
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
        let max_tokens = self.adaptive_max_tokens(task_id, actual_prompt_tokens, &budget);
        let enable_thinking = self.tasks.get(task_id).and_then(|task| {
            if task.suppress_thinking_next {
                Some(false)
            } else {
                None
            }
        });
        if let Some(task) = self.tasks.get_mut(task_id) {
            task.last_output_reserve = max_tokens as usize;
            task.output_budget_boost = false;
            task.suppress_thinking_next = false;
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
            max_tokens: Some(max_tokens),
            timeout_ms,
            stream: false,
            enable_thinking,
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
        let preferred_reserve = self.output_reserve.max(crate::limits::MIN_OUTPUT_TOKENS);
        match self
            .try_fit_task_request(
                task_id,
                tools,
                timeout_ms,
                cancellation,
                task_cancel,
                preferred_reserve,
            )
            .await
        {
            Ok(fitted) => Ok(fitted),
            Err(ModelError::ContextOverflow) if preferred_reserve > self.fit_output_reserve() => {
                self.try_fit_task_request(
                    task_id,
                    tools,
                    timeout_ms,
                    cancellation,
                    task_cancel,
                    self.fit_output_reserve(),
                )
                .await
            }
            Err(error) => Err(error),
        }
    }

    async fn try_fit_task_request(
        &self,
        task_id: &str,
        tools: &[serde_json::Value],
        timeout_ms: u64,
        cancellation: &CancellationToken,
        task_cancel: &CancellationToken,
        fit_reserve: usize,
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
        let mut clip_limit = TOOL_CONTEXT_CHAR_LIMIT;
        let mut keep_last = 6usize;
        context.clip_tool_outputs_limited(clip_limit);
        for _ in 0..24 {
            let budget =
                measure_request_budget(context.messages(), tools, fit_reserve, self.context_limit);
            let request = ChatRequest {
                messages: context.messages().to_vec(),
                model: None,
                tools: tools.to_vec(),
                tool_choice: Some(ToolChoice::Auto),
                temperature: None,
                max_tokens: Some(fit_reserve as u32),
                timeout_ms,
                stream: false,
                enable_thinking: None,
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
                    .saturating_add(fit_reserve)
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
            let before_messages = context.messages().len();
            let before_chars = context.tool_payload_chars();
            if let Ok(compacted) = compact_history_keep(&context, keep_last) {
                context = compacted;
            }
            context.clip_tool_outputs_limited(clip_limit);
            let mut shrunk = context.messages().len() < before_messages
                || context.tool_payload_chars() < before_chars;
            if !shrunk {
                while clip_limit > MIN_TOOL_CONTEXT_CHAR_LIMIT {
                    clip_limit = (clip_limit * 2 / 3).max(MIN_TOOL_CONTEXT_CHAR_LIMIT);
                    context.clip_tool_outputs_limited(clip_limit);
                    if context.tool_payload_chars() < before_chars
                        || context.messages().len() < before_messages
                    {
                        shrunk = true;
                        break;
                    }
                }
            }
            if shrunk {
                continue;
            }
            if keep_last > 2 {
                keep_last = if keep_last > 4 { 4 } else { 2 };
                if let Ok(compacted) = compact_history_keep(&context, keep_last) {
                    context = compacted;
                }
                context.clip_tool_outputs_limited(clip_limit);
                continue;
            }
            return Err(ModelError::ContextOverflow);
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
                    if let Ok(mut value) = serde_json::from_str::<serde_json::Value>(&message) {
                        if let Some(object) = value.as_object_mut() {
                            object.insert(
                                "replay_note".into(),
                                serde_json::json!("Bu sonuç önceki aynı çağrının tekrarıdır. Aynı araç ve argümanı tekrarlama. Elindeki sonucu değerlendir; görev bittiyse nihai cevap ver."),
                            );
                            message = value.to_string();
                        }
                    }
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
            if result.status != ExecutionStatus::Succeeded && result.tool_id != "learning.metrics" {
                self.record_in_task_tool_failure(task_id, &result);
            }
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

        if execution_results.iter().any(|item| {
            item.tool_id == "tool.activate" && item.status == ExecutionStatus::Succeeded
        }) {
            self.reload_created_tools()?;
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
                let count = {
                    let entry = task
                        .tool_fingerprint_counts
                        .entry(fingerprint.clone())
                        .or_insert(0);
                    *entry += 1;
                    *entry
                };
                task.repeated_tool_calls = count;
                task.last_tool_fingerprint = Some(fingerprint.clone());
                if count > max_repeated {
                    task.gateway_results.extend(gateway_results.clone());
                    task.execution_results.extend(execution_results.clone());
                    if !task.recovered_tool_fingerprints.contains(&fingerprint)
                        || task.repeat_recovery_grace
                    {
                        task.recovered_tool_fingerprints.insert(fingerprint);
                        task.repeat_recovery_offered = true;
                        task.repeat_recovery_grace = false;
                        task.context.push_user(REPEAT_RECOVER_PROMPT);
                        task.verified_success = false;
                        task.transition(TaskStatus::Running)?;
                        return Ok(ToolHandle::Continue);
                    }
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

    fn fit_output_reserve(&self) -> usize {
        crate::limits::MIN_OUTPUT_TOKENS
            .min(self.output_reserve.max(1))
            .max(1)
    }

    fn adaptive_max_tokens(
        &self,
        task_id: &str,
        actual_prompt_tokens: Option<usize>,
        budget: &maraton_model::RequestBudget,
    ) -> u32 {
        let prompt = actual_prompt_tokens.unwrap_or(budget.message_tokens + budget.tool_tokens);
        let remaining = self
            .context_limit
            .saturating_sub(prompt)
            .saturating_sub(CONTEXT_SAFETY_MARGIN)
            .max(1);
        let mut ceiling = self.output_reserve.max(1);
        if self
            .tasks
            .get(task_id)
            .is_some_and(|task| task.output_budget_boost)
        {
            ceiling = ceiling.saturating_mul(2).min(2048);
        }
        remaining.min(ceiling).max(1) as u32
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

#[cfg(test)]
mod tests {
    use super::clip_memory_title;

    #[test]
    fn clip_memory_title_does_not_panic_on_multibyte_boundary() {
        let goal = "Az önce oluşturduğun 'gizli proje kodu' kaydını memory.get ile oku. İçerik tam olarak MARATON-LIVE-TOKEN-42 mavi kutu olmalı. Eksikse memory.update ile tam içeriği yaz, sonra memory.get ile doğrula.";
        let combined = format!("aday deneyim: {goal}");
        assert!(
            combined.len() > 180 && !combined.is_char_boundary(180),
            "test girdisi 180. baytta çok baytlı karakter kesmeli"
        );
        let title = clip_memory_title("aday deneyim: ", goal);
        assert!(title.len() <= 180);
        assert!(title.is_char_boundary(title.len()));
        assert!(title.starts_with("aday deneyim: "));
        assert!(combined.starts_with(&title));
    }
}
