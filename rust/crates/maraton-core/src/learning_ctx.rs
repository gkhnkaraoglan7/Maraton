use maraton_memory::MemoryHub;
use maraton_tools::{CancellationSupport, HandlerContext, HandlerError, ToolGateway, ToolHandler};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::sync::Arc;

pub fn install_learning_tools(
    gateway: &mut ToolGateway,
    memory: Arc<MemoryHub>,
) -> Result<(), String> {
    gateway.register_tool(
        "learning.metrics",
        "learning.metrics",
        "Öğrenme ölçülerini okur. Policy değiştirmez. verified_success üretmez.",
        json!({
            "type": "object",
            "properties": {},
            "additionalProperties": false
        }),
        json!({
            "type": "object",
            "properties": {
                "experience_total": {"type": "integer"},
                "candidate_experience": {"type": "integer"},
                "verified_success_experiences": {"type": "integer"},
                "policy_mutated": {"type": "boolean"},
                "source_mutated": {"type": "boolean"}
            },
            "required": [
                "experience_total",
                "candidate_experience",
                "verified_success_experiences",
                "policy_mutated",
                "source_mutated"
            ],
            "additionalProperties": true
        }),
        vec!["observe".into()],
        "observation",
        5.0,
        "none",
        "idempotent",
        true,
    )?;
    gateway.register_handler(
        "learning.metrics",
        Arc::new(LearningMetricsHandler { memory }),
    );
    Ok(())
}

struct LearningMetricsHandler {
    memory: Arc<MemoryHub>,
}

#[async_trait::async_trait]
impl ToolHandler for LearningMetricsHandler {
    fn cancellation_support(&self) -> CancellationSupport {
        CancellationSupport::Uncancellable
    }

    async fn run(&self, _context: HandlerContext) -> Result<Value, HandlerError> {
        let experiences = self
            .memory
            .with_reader(|reader| reader.list_memories(Some("experience"), Some("active"), 500, 0))
            .map_err(|err| HandlerError::Failed(err.to_string()))?;
        let skills = self
            .memory
            .with_reader(|reader| reader.list_memories(Some("skill"), Some("active"), 500, 0))
            .map_err(|err| HandlerError::Failed(err.to_string()))?;
        let research = self
            .memory
            .with_reader(|reader| reader.list_memories(Some("project"), Some("active"), 500, 0))
            .map_err(|err| HandlerError::Failed(err.to_string()))?;

        let mut candidate_experience = 0i64;
        let mut verified_success_experiences = 0i64;
        let mut causes: BTreeMap<String, i64> = BTreeMap::new();
        for record in &experiences {
            let verified = record
                .metadata
                .get("verified_success")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            if verified {
                verified_success_experiences += 1;
            }
            if record.tags.iter().any(|tag| tag == "candidate")
                || record.title.starts_with("aday deneyim")
            {
                candidate_experience += 1;
            }
            if let Some(cause) = record.metadata.get("cause").and_then(Value::as_str) {
                *causes.entry(cause.to_string()).or_insert(0) += 1;
            }
        }
        let repeated_failures: Vec<Value> = causes
            .into_iter()
            .filter(|(_, count)| *count >= 2)
            .map(|(cause, count)| json!({"cause": cause, "count": count}))
            .collect();
        let mut skill_lifecycle = BTreeMap::<String, i64>::new();
        for record in &skills {
            let life = record
                .metadata
                .get("skill_lifecycle")
                .and_then(Value::as_str)
                .unwrap_or("candidate")
                .to_string();
            *skill_lifecycle.entry(life).or_insert(0) += 1;
        }
        let research_count = research
            .iter()
            .filter(|record| record.metadata.get("research") == Some(&Value::Bool(true)))
            .count() as i64;
        Ok(json!({
            "experience_total": experiences.len() as i64,
            "candidate_experience": candidate_experience,
            "verified_success_experiences": verified_success_experiences,
            "repeated_failures": repeated_failures,
            "skill_lifecycle": skill_lifecycle,
            "research_records": research_count,
            "policy_mutated": false,
            "source_mutated": false
        }))
    }
}
