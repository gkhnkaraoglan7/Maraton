use crate::error::CoreError;
use crate::limits::AgentLimits;
use crate::planner::ValidatedPlan;
use chrono::{SecondsFormat, Utc};
use maraton_model::{CancellationToken, ConversationContext};
use maraton_tools::{ExecutionResult, GatewayResult};
use maraton_verification::{VerificationRule, VerificationStatus};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use uuid::Uuid;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum TaskStatus {
    Created,
    Running,
    Planning,
    AwaitingToolExecution,
    Completed,
    Failed,
    Cancelled,
    NeedsUserInput,
    AwaitingApproval,
}

impl TaskStatus {
    pub fn is_terminal(self) -> bool {
        matches!(self, Self::Completed | Self::Failed | Self::Cancelled)
    }

    pub fn is_paused(self) -> bool {
        matches!(self, Self::NeedsUserInput | Self::AwaitingApproval)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ToolCallCandidate {
    pub call_id: String,
    pub tool_id: String,
    pub arguments: Value,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StepRecord {
    pub turn: u32,
    pub decision: String,
    pub detail: String,
}

#[derive(Debug, Clone)]
pub struct Task {
    pub id: String,
    pub goal: String,
    pub status: TaskStatus,
    pub created_at: String,
    pub started_at: Option<String>,
    pub finished_at: Option<String>,
    pub model_turns: u32,
    pub max_turns: u32,
    pub last_model_response: Option<String>,
    pub error: Option<String>,
    pub plan_history: Vec<ValidatedPlan>,
    pub step_history: Vec<StepRecord>,
    pub tool_candidates: Vec<ToolCallCandidate>,
    pub gateway_results: Vec<GatewayResult>,
    pub execution_results: Vec<ExecutionResult>,
    pub cancelled: bool,
    pub last_decision: Option<String>,
    pub final_answer: Option<String>,
    pub user_question: Option<String>,
    pub completion_claim: bool,
    pub verified_success: bool,
    pub verification_status: Option<VerificationStatus>,
    pub verification_reason: Option<String>,
    pub verification_rules: Vec<VerificationRule>,
    pub context_messages: Vec<String>,
    pub(crate) context: ConversationContext,
    pub(crate) cancel_token: CancellationToken,
    pub(crate) last_fingerprint: Option<String>,
    pub(crate) repeated_decisions: u32,
    pub(crate) started_instant: Option<std::time::Instant>,
    pub reasoning_present: bool,
    pub(crate) reasoning_continuations: u32,
    pub(crate) invalid_decision_recoveries: u32,
    pub(crate) verification_repair_offered: u32,
    pub memory_hit_ids: Vec<String>,
    pub last_request_message_tokens: usize,
    pub last_request_tool_tokens: usize,
    pub last_output_reserve: usize,
    pub model_calls: u32,
    pub last_prompt_tokens: Option<u32>,
    pub last_completion_tokens: Option<u32>,
    pub last_prompt_tokens_budget: Option<usize>,
    pub token_count_kind: String,
    pub request_message_history: Vec<Vec<maraton_model::ChatMessage>>,
    pub(crate) used_call_ids: std::collections::HashSet<String>,
    pub(crate) last_tool_fingerprint: Option<String>,
    pub(crate) repeated_tool_calls: u32,
    pub(crate) repeat_recovery_offered: bool,
    pub(crate) tool_fingerprint_counts: std::collections::HashMap<String, u32>,
    pub(crate) recovered_tool_fingerprints: std::collections::HashSet<String>,
    pub(crate) repeat_recovery_grace: bool,
    pub(crate) needs_user_recoveries: u32,
    pub(crate) output_budget_boost: bool,
    pub(crate) suppress_thinking_next: bool,
    pub pending_approval_id: Option<String>,
    pub pending_tool_id: Option<String>,
    pub pending_call_id: Option<String>,
    pub pending_arguments: Option<Value>,
    pub granted_approval_id: Option<String>,
}

impl Task {
    pub fn new(goal: impl Into<String>, limits: AgentLimits) -> Self {
        Self::with_context_limit(goal, limits, 4096)
    }

    pub fn with_context_limit(
        goal: impl Into<String>,
        limits: AgentLimits,
        context_limit: usize,
    ) -> Self {
        Self {
            id: Uuid::new_v4().to_string(),
            goal: goal.into(),
            status: TaskStatus::Created,
            created_at: now_rfc3339(),
            started_at: None,
            finished_at: None,
            model_turns: 0,
            max_turns: limits.max_turns,
            last_model_response: None,
            error: None,
            plan_history: Vec::new(),
            step_history: Vec::new(),
            tool_candidates: Vec::new(),
            gateway_results: Vec::new(),
            execution_results: Vec::new(),
            cancelled: false,
            last_decision: None,
            final_answer: None,
            user_question: None,
            completion_claim: false,
            verified_success: false,
            verification_status: None,
            verification_reason: None,
            verification_rules: Vec::new(),
            context_messages: Vec::new(),
            context: ConversationContext::new(context_limit),
            cancel_token: CancellationToken::new(),
            last_fingerprint: None,
            repeated_decisions: 0,
            started_instant: None,
            reasoning_present: false,
            reasoning_continuations: 0,
            invalid_decision_recoveries: 0,
            verification_repair_offered: 0,
            memory_hit_ids: Vec::new(),
            last_request_message_tokens: 0,
            last_request_tool_tokens: 0,
            last_output_reserve: 0,
            model_calls: 0,
            last_prompt_tokens: None,
            last_completion_tokens: None,
            last_prompt_tokens_budget: None,
            token_count_kind: "approximate".into(),
            request_message_history: Vec::new(),
            used_call_ids: std::collections::HashSet::new(),
            last_tool_fingerprint: None,
            repeated_tool_calls: 0,
            repeat_recovery_offered: false,
            tool_fingerprint_counts: std::collections::HashMap::new(),
            recovered_tool_fingerprints: std::collections::HashSet::new(),
            repeat_recovery_grace: false,
            needs_user_recoveries: 0,
            output_budget_boost: false,
            suppress_thinking_next: false,
            pending_approval_id: None,
            pending_tool_id: None,
            pending_call_id: None,
            pending_arguments: None,
            granted_approval_id: None,
        }
    }

    pub fn transition(&mut self, next: TaskStatus) -> Result<(), CoreError> {
        if !can_transition(self.status, next) {
            return Err(CoreError::Transition(format!(
                "geçersiz görev geçişi: {:?} -> {:?}",
                self.status, next
            )));
        }
        self.status = next;
        if next.is_terminal() && self.finished_at.is_none() {
            self.finished_at = Some(now_rfc3339());
        }
        self.verified_success = false;
        Ok(())
    }

    pub fn sync_context_messages(&mut self) {
        self.context_messages = self
            .context
            .messages()
            .iter()
            .map(|item| item.content.clone())
            .collect();
        self.verified_success = false;
    }

    pub fn mark_started(&mut self) {
        if self.started_at.is_none() {
            self.started_at = Some(now_rfc3339());
            self.started_instant = Some(std::time::Instant::now());
        }
    }

    pub fn fail(&mut self, decision: &str, error: impl Into<String>) {
        self.last_decision = Some(decision.into());
        self.error = Some(error.into());
        self.completion_claim = false;
        self.verified_success = false;
        let _ = self.transition(TaskStatus::Failed);
        if self.status != TaskStatus::Failed {
            self.status = TaskStatus::Failed;
            self.finished_at = Some(now_rfc3339());
        }
    }

    pub fn cancel(&mut self) {
        self.cancelled = true;
        self.cancel_token.cancel();
        self.completion_claim = false;
        self.verified_success = false;
        if !self.status.is_terminal() && self.transition(TaskStatus::Cancelled).is_err() {
            self.status = TaskStatus::Cancelled;
            self.finished_at = Some(now_rfc3339());
        }
    }
}

fn can_transition(from: TaskStatus, to: TaskStatus) -> bool {
    use TaskStatus::*;
    if from == to {
        return matches!(from, Running | Planning);
    }
    matches!(
        (from, to),
        (Created, Running | Failed | Cancelled)
            | (
                Running,
                Planning
                    | AwaitingToolExecution
                    | Completed
                    | Failed
                    | Cancelled
                    | NeedsUserInput
                    | AwaitingApproval
            )
            | (
                Planning,
                Running
                    | AwaitingToolExecution
                    | Completed
                    | Failed
                    | Cancelled
                    | NeedsUserInput
                    | AwaitingApproval
            )
            | (
                AwaitingToolExecution,
                Running | Cancelled | Failed | AwaitingApproval
            )
            | (NeedsUserInput, Running | Cancelled | Failed)
            | (AwaitingApproval, Running | Cancelled | Failed)
    )
}

fn now_rfc3339() -> String {
    Utc::now().to_rfc3339_opts(SecondsFormat::Millis, true)
}
