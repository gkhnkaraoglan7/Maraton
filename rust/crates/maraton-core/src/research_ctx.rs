use maraton_memory::{CreateMemory, MemoryHub, SearchMemory};
use maraton_tools::{
    read_file_bytes, CancellationSupport, HandlerContext, HandlerError, ProjectScope, ToolGateway,
    ToolHandler,
};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::sync::Arc;

pub fn install_research_tools(
    gateway: &mut ToolGateway,
    memory: Arc<MemoryHub>,
    project_root: &std::path::Path,
) -> Result<(), String> {
    let scope = ProjectScope::new(project_root)?;
    gateway.register_tool(
        "research.record",
        "research.record",
        "Kaynak dosyadan bulguyu kaydeder. finding kaynakta yoksa reddeder.",
        json!({
            "type": "object",
            "properties": {
                "title": {"type": "string", "minLength": 1},
                "source_path": {"type": "string", "minLength": 1},
                "finding": {"type": "string", "minLength": 1}
            },
            "required": ["title", "source_path", "finding"],
            "additionalProperties": false
        }),
        json!({
            "type": "object",
            "properties": {
                "memory_id": {"type": "string"},
                "source_path": {"type": "string"},
                "source_sha256": {"type": "string"}
            },
            "required": ["memory_id", "source_path", "source_sha256"],
            "additionalProperties": true
        }),
        vec!["observe".into()],
        "observation",
        5.0,
        "none",
        "non_idempotent",
        true,
    )?;
    gateway.register_handler(
        "research.record",
        Arc::new(ResearchRecordHandler {
            memory: Arc::clone(&memory),
            scope: scope.clone(),
        }),
    );

    gateway.register_tool(
        "research.recall",
        "research.recall",
        "Kayıtlı araştırma bulgularını getirir. memory.search özeti yetmez; kabul kodu için research.recall çağır.",
        json!({
            "type": "object",
            "properties": {
                "query": {"type": "string", "minLength": 1}
            },
            "required": ["query"],
            "additionalProperties": false
        }),
        json!({
            "type": "object",
            "properties": {
                "hits": {"type": "array"}
            },
            "required": ["hits"],
            "additionalProperties": false
        }),
        vec!["observe".into()],
        "observation",
        5.0,
        "none",
        "idempotent",
        true,
    )?;
    gateway.register_handler(
        "research.recall",
        Arc::new(ResearchRecallHandler { memory }),
    );
    Ok(())
}

struct ResearchRecordHandler {
    memory: Arc<MemoryHub>,
    scope: ProjectScope,
}

#[async_trait::async_trait]
impl ToolHandler for ResearchRecordHandler {
    fn cancellation_support(&self) -> CancellationSupport {
        CancellationSupport::Cooperative
    }

    async fn run(&self, context: HandlerContext) -> Result<Value, HandlerError> {
        let title = required_str(&context.arguments, "title")?;
        let source_path = required_str(&context.arguments, "source_path")?;
        let finding = required_str(&context.arguments, "finding")?;
        let (mut file, resolved, _) = self
            .scope
            .open_file(source_path)
            .map_err(HandlerError::Failed)?;
        let bytes = read_file_bytes(&mut file, 256_000).map_err(HandlerError::Failed)?;
        let source = String::from_utf8_lossy(&bytes);
        if !source.contains(finding) {
            return Err(HandlerError::Failed(
                "finding kaynak dosyada yok; uydurma kayıt reddedildi".into(),
            ));
        }
        let digest = hex_sha256(&bytes);
        let metadata = json!({
            "research": true,
            "source_path": source_path,
            "resolved_path": resolved,
            "source_sha256": digest,
        });
        let tags = vec!["research".to_string()];
        let record = self
            .memory
            .with_writer(|engine| {
                engine.create_memory(CreateMemory {
                    category: "project",
                    title,
                    content: finding,
                    tags: &tags,
                    source: "research",
                    confidence: 0.8,
                    importance: 70,
                    metadata: Some(&metadata),
                    memory_id: None,
                    status: "active",
                })
            })
            .map_err(|err| HandlerError::Failed(err.to_string()))?;
        Ok(json!({
            "memory_id": record.memory_id,
            "source_path": source_path,
            "source_sha256": digest,
            "content": record.content,
        }))
    }
}

struct ResearchRecallHandler {
    memory: Arc<MemoryHub>,
}

#[async_trait::async_trait]
impl ToolHandler for ResearchRecallHandler {
    fn cancellation_support(&self) -> CancellationSupport {
        CancellationSupport::Uncancellable
    }

    async fn run(&self, context: HandlerContext) -> Result<Value, HandlerError> {
        let query = required_str(&context.arguments, "query")?;
        let hits = self
            .memory
            .with_reader(|engine| {
                engine.search_memory(SearchMemory {
                    query: Some(query),
                    category: Some("project"),
                    tags: None,
                    status: Some("active"),
                    sort_by: "confidence",
                    limit: 8,
                    offset: 0,
                })
            })
            .map_err(|err| HandlerError::Failed(err.to_string()))?;
        let mut detailed = Vec::new();
        for hit in hits {
            let record = self
                .memory
                .get_memory(&hit.memory_id, false, false)
                .map_err(|err| HandlerError::Failed(err.to_string()))?;
            if record.metadata.get("research") != Some(&Value::Bool(true)) {
                continue;
            }
            detailed.push(json!({
                "memory_id": record.memory_id,
                "title": record.title,
                "content": record.content,
                "source_path": record.metadata.get("source_path"),
                "source_sha256": record.metadata.get("source_sha256"),
            }));
        }
        Ok(json!({ "hits": detailed }))
    }
}

fn required_str<'a>(arguments: &'a Value, key: &str) -> Result<&'a str, HandlerError> {
    arguments
        .get(key)
        .and_then(Value::as_str)
        .filter(|value| !value.trim().is_empty())
        .ok_or_else(|| HandlerError::Failed(format!("{key} zorunludur")))
}

fn hex_sha256(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    digest.iter().map(|byte| format!("{byte:02x}")).collect()
}
