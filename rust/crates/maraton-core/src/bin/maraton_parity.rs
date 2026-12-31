use maraton_memory::{CreateMemory, MemoryEngine, SearchMemory};
use maraton_policy::{hash_arguments, load_policy_config, CallContext, PolicyEngine};
use maraton_tools::{validate_instance, ToolGateway, ToolRegistry};
use serde_json::json;
use std::collections::HashSet;
use std::env;
use std::path::PathBuf;
use std::time::Instant;

fn main() {
    let mut args = env::args().skip(1);
    let command = args.next().unwrap_or_else(|| "help".into());
    match command.as_str() {
        "policy" => print_policy(),
        "schema" => print_schema(),
        "registry" => print_registry(),
        "memory-roundtrip" => memory_roundtrip(args.next()),
        "bench" => bench(args.next()),
        _ => eprintln!("commands: policy schema registry memory-roundtrip bench"),
    }
}

fn print_policy() {
    let engine = PolicyEngine::new(load_policy_config(None, None).expect("policy"));
    let unknown = engine.evaluate(
        "missing.tool",
        None,
        &CallContext {
            granted_permissions: HashSet::new(),
            ..CallContext::default()
        },
    );
    println!(
        "{}",
        json!({
            "unknown_reason": unknown.reason,
            "unknown_decision": unknown.decision.as_str(),
            "policy_version": unknown.policy_version,
            "approval_hash": hash_arguments(&json!({"path": "a.txt"})).unwrap(),
        })
    );
}

fn print_schema() {
    let schema = json!({
        "type": "object",
        "properties": {"path": {"type": "string", "minLength": 1}},
        "required": ["path"],
        "additionalProperties": false
    });
    let ok = validate_instance(&json!({"path": "readme"}), &schema, "$").is_ok();
    let bad = validate_instance(&json!({"path": 1}), &schema, "$").is_err();
    println!("{}", json!({"valid": ok, "invalid_rejected": bad}));
}

fn print_registry() {
    let mut registry = ToolRegistry::new();
    registry
        .register(
            "observe.status",
            "observe.status",
            "test tool",
            json!({"type":"object","properties":{"path":{"type":"string"}},"required":["path"],"additionalProperties":false}),
            json!({"type":"object","properties":{"ok":{"type":"boolean"}},"required":["ok"],"additionalProperties":false}),
            vec!["observe".into()],
            "observation",
            5.0,
            "none",
            "idempotent",
            true,
        )
        .expect("register");
    let found = registry.get("observe.status").expect("lookup");
    println!(
        "{}",
        json!({"tool_id": found.tool_id, "enabled": found.enabled, "risk": found.risk_level.as_str()})
    );
}

fn memory_roundtrip(db: Option<String>) {
    let root = PathBuf::from(db.unwrap_or_else(|| "/tmp/maraton-rust-memory".into()));
    let engine = MemoryEngine::open(&root).expect("open");
    if let Ok(record) = engine.get_memory("mem-parity-1", false, false) {
        let hits = engine
            .search_memory(SearchMemory {
                query: Some("paritytoken"),
                category: None,
                tags: None,
                status: Some("active"),
                sort_by: "updated_at",
                limit: 10,
                offset: 0,
            })
            .expect("search");
        println!(
            "{}",
            json!({
                "memory_id": record.memory_id,
                "title": record.title,
                "content": record.content,
                "fts_hits": hits.len(),
            })
        );
        return;
    }
    let created = engine
        .create_memory(CreateMemory {
            category: "user",
            title: "parity",
            content: "paritytoken kayit",
            tags: &["parity".into()],
            source: "parity",
            confidence: 0.5,
            importance: 50,
            metadata: None,
            memory_id: Some("mem-parity-1"),
            status: "active",
        })
        .expect("create");
    println!("{}", json!({"created": created.memory_id}));
}

fn bench(root: Option<String>) {
    let root = PathBuf::from(root.unwrap_or_else(|| "/tmp/maraton-rust-bench".into()));
    let engine = MemoryEngine::open(&root).expect("open");
    let n = 200usize;
    let mut insert_samples = Vec::new();
    for index in 0..n {
        let start = Instant::now();
        engine
            .create_memory(CreateMemory {
                category: "user",
                title: &format!("bench {index}"),
                content: "bench content paritytoken",
                tags: &["bench".into()],
                source: "bench",
                confidence: 0.5,
                importance: 50,
                metadata: None,
                memory_id: Some(&format!("mem-bench-{index}")),
                status: "active",
            })
            .expect("insert");
        insert_samples.push(start.elapsed().as_secs_f64() * 1000.0);
    }
    let mut lookup_samples = Vec::new();
    for index in 0..n {
        let start = Instant::now();
        engine
            .get_memory(&format!("mem-bench-{index}"), false, false)
            .expect("lookup");
        lookup_samples.push(start.elapsed().as_secs_f64() * 1000.0);
    }
    let mut search_samples = Vec::new();
    for _ in 0..n {
        let start = Instant::now();
        engine
            .search_memory(SearchMemory {
                query: Some("paritytoken"),
                category: Some("user"),
                tags: None,
                status: Some("active"),
                sort_by: "updated_at",
                limit: 20,
                offset: 0,
            })
            .expect("search");
        search_samples.push(start.elapsed().as_secs_f64() * 1000.0);
    }
    let policy = PolicyEngine::new(load_policy_config(None, None).expect("policy"));
    let mut registry = ToolRegistry::new();
    registry
        .register(
            "observe.status",
            "status",
            "desc",
            json!({"type":"object","properties":{"path":{"type":"string","minLength":1}},"required":["path"],"additionalProperties":false}),
            json!({"type":"object","properties":{"ok":{"type":"boolean"}},"required":["ok"],"additionalProperties":false}),
            vec!["observe".into()],
            "observation",
            5.0,
            "none",
            "idempotent",
            true,
        )
        .unwrap();
    let tool = registry.get("observe.status").unwrap();
    let mut policy_samples = Vec::new();
    for _ in 0..n {
        let start = Instant::now();
        let _ = policy.evaluate(
            "observe.status",
            Some(&tool),
            &CallContext {
                granted_permissions: HashSet::from(["observe".into()]),
                ..CallContext::default()
            },
        );
        policy_samples.push(start.elapsed().as_secs_f64() * 1000.0);
    }
    let schema = json!({"type":"object","properties":{"path":{"type":"string","minLength":1}},"required":["path"],"additionalProperties":false});
    let mut schema_samples = Vec::new();
    for _ in 0..n {
        let start = Instant::now();
        let _ = validate_instance(&json!({"path":"readme"}), &schema, "$");
        schema_samples.push(start.elapsed().as_secs_f64() * 1000.0);
    }
    let mut lookup_registry_samples = Vec::new();
    for _ in 0..n {
        let start = Instant::now();
        let _ = registry.get("observe.status");
        lookup_registry_samples.push(start.elapsed().as_secs_f64() * 1000.0);
    }
    let _ = hash_arguments(&json!({"path":"a.txt"}));
    let _gateway = ToolGateway::new(registry, policy);
    println!(
        "{}",
        json!({
            "runtime": "rust",
            "ops": n,
            "rss_kb": rss_kb(),
            "insert": stats(&insert_samples),
            "lookup": stats(&lookup_samples),
            "fts5": stats(&search_samples),
            "policy": stats(&policy_samples),
            "schema": stats(&schema_samples),
            "registry": stats(&lookup_registry_samples),
        })
    );
}

fn stats(samples: &[f64]) -> serde_json::Value {
    let mut values = samples.to_vec();
    values.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let avg = values.iter().sum::<f64>() / values.len() as f64;
    json!({
        "avg_ms": avg,
        "p50_ms": percentile(&values, 0.50),
        "p95_ms": percentile(&values, 0.95),
        "count": values.len(),
    })
}

fn percentile(sorted: &[f64], pct: f64) -> f64 {
    if sorted.is_empty() {
        return 0.0;
    }
    let index = ((sorted.len() as f64 - 1.0) * pct).round() as usize;
    sorted[index]
}

fn rss_kb() -> u64 {
    std::fs::read_to_string("/proc/self/status")
        .ok()
        .and_then(|text| {
            text.lines().find_map(|line| {
                line.strip_prefix("VmRSS:")
                    .and_then(|rest| rest.split_whitespace().next())
                    .and_then(|value| value.parse().ok())
            })
        })
        .unwrap_or(0)
}
