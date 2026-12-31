use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlanStep {
    pub id: String,
    pub description: String,
}

/// Modelin ürettiği ham plan. Core doğrulamasından geçmeden güvenilir sayılmaz.
#[derive(Debug, Clone, PartialEq)]
pub struct ModelPlan {
    pub raw: Value,
}

/// Core tarafından doğrulanmış plan.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ValidatedPlan {
    pub steps: Vec<PlanStep>,
    pub produced_by_model: bool,
    pub validated_by_core: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlanValidationError(pub String);

pub fn parse_model_plan(raw: &Value) -> ModelPlan {
    ModelPlan { raw: raw.clone() }
}

pub fn validate_plan(model_plan: &ModelPlan) -> Result<ValidatedPlan, PlanValidationError> {
    let object = model_plan
        .raw
        .as_object()
        .ok_or_else(|| PlanValidationError("plan nesne olmalıdır".into()))?;
    let steps_value = object
        .get("steps")
        .ok_or_else(|| PlanValidationError("plan.steps zorunludur".into()))?;
    let steps = steps_value
        .as_array()
        .ok_or_else(|| PlanValidationError("plan.steps dizi olmalıdır".into()))?;
    if steps.is_empty() {
        return Err(PlanValidationError(
            "plan en az bir adım içermelidir".into(),
        ));
    }
    let mut validated = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for (index, step) in steps.iter().enumerate() {
        let step_object = step
            .as_object()
            .ok_or_else(|| PlanValidationError(format!("adım {index} nesne olmalıdır")))?;
        let id = step_object
            .get("id")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .ok_or_else(|| PlanValidationError(format!("adım {index} id eksik")))?;
        let description = step_object
            .get("description")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .ok_or_else(|| PlanValidationError(format!("adım {index} description eksik")))?;
        if !seen.insert(id.to_string()) {
            return Err(PlanValidationError(format!("yinelenen adım id: {id}")));
        }
        validated.push(PlanStep {
            id: id.to_string(),
            description: description.to_string(),
        });
    }
    Ok(ValidatedPlan {
        steps: validated,
        produced_by_model: true,
        validated_by_core: true,
    })
}
