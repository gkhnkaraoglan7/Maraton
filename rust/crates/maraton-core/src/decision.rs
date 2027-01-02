use crate::planner::{parse_model_plan, validate_plan, ValidatedPlan};
use maraton_model::ChatResponse;
use serde::Deserialize;
use serde_json::Value;

#[derive(Debug, Clone, PartialEq)]
pub enum ModelDecision {
    FinalAnswer { answer: String },
    ContinuePlanning { plan: ValidatedPlan },
    ToolCallRequested,
    NeedsUserInput { question: String },
    ModelError { message: String },
    IncompleteReasoning,
    TruncatedOutput,
    InvalidDecision { reason: String },
}

impl ModelDecision {
    pub fn kind_name(&self) -> &'static str {
        match self {
            Self::FinalAnswer { .. } => "FinalAnswer",
            Self::ContinuePlanning { .. } => "ContinuePlanning",
            Self::ToolCallRequested => "ToolCallRequested",
            Self::NeedsUserInput { .. } => "NeedsUserInput",
            Self::ModelError { .. } => "ModelError",
            Self::IncompleteReasoning => "IncompleteReasoning",
            Self::TruncatedOutput => "TruncatedOutput",
            Self::InvalidDecision { .. } => "InvalidDecision",
        }
    }

    pub fn fingerprint(&self) -> String {
        match self {
            Self::FinalAnswer { answer } => format!("FinalAnswer:{answer}"),
            Self::ContinuePlanning { plan } => {
                let steps = plan
                    .steps
                    .iter()
                    .map(|step| format!("{}:{}", step.id, step.description))
                    .collect::<Vec<_>>()
                    .join("|");
                format!("ContinuePlanning:{steps}")
            }
            Self::ToolCallRequested => "ToolCallRequested".into(),
            Self::NeedsUserInput { question } => format!("NeedsUserInput:{question}"),
            Self::ModelError { message } => format!("ModelError:{message}"),
            Self::IncompleteReasoning => "IncompleteReasoning".into(),
            Self::TruncatedOutput => "TruncatedOutput".into(),
            Self::InvalidDecision { reason } => format!("InvalidDecision:{reason}"),
        }
    }
}

#[derive(Debug, Deserialize)]
struct DecisionEnvelope {
    decision: Option<String>,
    answer: Option<String>,
    question: Option<String>,
    plan: Option<Value>,
}

pub fn classify_model_response(response: &ChatResponse) -> ModelDecision {
    if !response.tool_calls.is_empty() {
        return ModelDecision::ToolCallRequested;
    }
    if response.finish_reason.as_deref() == Some("length") {
        return ModelDecision::TruncatedOutput;
    }
    let Some(content) = response.visible_content() else {
        if response.is_reasoning_only() {
            return ModelDecision::IncompleteReasoning;
        }
        return ModelDecision::InvalidDecision {
            reason: "model boş veya eksik yanıt verdi".into(),
        };
    };
    let stripped = strip_markdown_fence(content);
    if stripped.starts_with('{') {
        return classify_json_decision(stripped);
    }
    if let Some(question) = free_text_user_question(content) {
        return ModelDecision::NeedsUserInput { question };
    }
    ModelDecision::FinalAnswer {
        answer: content.to_string(),
    }
}

fn free_text_user_question(content: &str) -> Option<String> {
    let text = content.trim();
    if text.is_empty() || text.len() > 500 {
        return None;
    }
    let lower = text.to_lowercase();
    let asks_missing_info = [
        "hangi",
        "lütfen",
        "belirtiniz",
        "belirtin",
        "söyleyin",
        "söyle",
        "bilmiyorum",
        "eksik",
        "dosya yolu",
        "hangi dosya",
    ]
    .iter()
    .any(|needle| lower.contains(needle));
    let directed_at_user = text.contains('?')
        || lower.contains("lütfen")
        || lower.contains("belirtiniz")
        || lower.contains("belirtin")
        || lower.contains("bilmiyorum");
    (asks_missing_info && directed_at_user).then(|| text.to_string())
}

fn classify_json_decision(content: &str) -> ModelDecision {
    let parsed: Value = match serde_json::from_str(content) {
        Ok(value) => value,
        Err(_) => {
            return ModelDecision::InvalidDecision {
                reason: "model kararı JSON olarak çözülemedi".into(),
            };
        }
    };
    let envelope: DecisionEnvelope = match serde_json::from_value(parsed) {
        Ok(value) => value,
        Err(_) => {
            return ModelDecision::InvalidDecision {
                reason: "model kararı beklenen alanları taşımıyor".into(),
            };
        }
    };
    let Some(decision) = envelope
        .decision
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
    else {
        return ModelDecision::InvalidDecision {
            reason: "decision alanı eksik".into(),
        };
    };
    match decision {
        "final_answer" => {
            let answer = envelope
                .answer
                .as_deref()
                .map(str::trim)
                .filter(|value| !value.is_empty());
            match answer {
                Some(answer) => ModelDecision::FinalAnswer {
                    answer: answer.to_string(),
                },
                None => ModelDecision::InvalidDecision {
                    reason: "final_answer için answer zorunludur".into(),
                },
            }
        }
        "continue_planning" => {
            let Some(plan_value) = envelope.plan.as_ref() else {
                return ModelDecision::InvalidDecision {
                    reason: "continue_planning için plan zorunludur".into(),
                };
            };
            match validate_plan(&parse_model_plan(plan_value)) {
                Ok(plan) => ModelDecision::ContinuePlanning { plan },
                Err(err) => ModelDecision::InvalidDecision { reason: err.0 },
            }
        }
        "needs_user_input" => {
            let question = envelope
                .question
                .as_deref()
                .map(str::trim)
                .filter(|value| !value.is_empty());
            match question {
                Some(question) => ModelDecision::NeedsUserInput {
                    question: question.to_string(),
                },
                None => ModelDecision::InvalidDecision {
                    reason: "needs_user_input için question zorunludur".into(),
                },
            }
        }
        "tool_call" => ModelDecision::InvalidDecision {
            reason: "tool_call kararı yapılandırılmış tool_calls alanı olmadan kabul edilmez"
                .into(),
        },
        other => ModelDecision::InvalidDecision {
            reason: format!("bilinmeyen decision: {other}"),
        },
    }
}

fn strip_markdown_fence(content: &str) -> &str {
    let trimmed = content.trim();
    let without_start = trimmed
        .strip_prefix("```json")
        .or_else(|| trimmed.strip_prefix("```"))
        .unwrap_or(trimmed)
        .trim();
    without_start
        .strip_suffix("```")
        .unwrap_or(without_start)
        .trim()
}
