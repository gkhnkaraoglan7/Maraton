use maraton_core::MaratonCore;
use maraton_memory::{CreateMemory, SearchMemory};
use maraton_tools::{ExecutionCancel, ExecutionStatus, InvokeRequest};
use serde_json::json;
use std::collections::HashSet;
use std::fs;
use std::sync::{Arc, Barrier};
use std::thread;

fn temp_root(name: &str) -> std::path::PathBuf {
    let root = std::env::temp_dir().join(format!(
        "maraton-core-memory-{name}-{}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    fs::create_dir_all(&root).unwrap();
    root
}

#[tokio::test]
async fn core_memory_paths_use_concurrent_architecture() {
    let root = temp_root("paths");
    let mut core = MaratonCore::open_disconnected(&root).unwrap();
    core.with_memory_mut(|engine| {
        engine
            .create_memory(CreateMemory {
                category: "experience",
                title: "core arama",
                content:
                    "core with_memory ve memory.search ayni mimariyi kullanir core-search-token",
                tags: &[],
                source: "test",
                confidence: 0.9,
                importance: 80,
                metadata: None,
                memory_id: Some("mem-core-1"),
                status: "active",
            })
            .map_err(|err| maraton_core::CoreError::Memory(err.to_string()))?;
        Ok(())
    })
    .unwrap();
    let content = core
        .with_memory(|reader| {
            reader
                .get_memory("mem-core-1", false, false)
                .map(|record| record.content)
                .map_err(|err| maraton_core::CoreError::Memory(err.to_string()))
        })
        .unwrap();
    assert!(content.contains("core-search-token"));
    let hits = core
        .with_memory(|reader| {
            reader
                .search_memory(SearchMemory {
                    query: Some("core-search-token"),
                    category: None,
                    tags: None,
                    status: Some("active"),
                    sort_by: "confidence",
                    limit: 8,
                    offset: 0,
                })
                .map_err(|err| maraton_core::CoreError::Memory(err.to_string()))
        })
        .unwrap();
    assert_eq!(hits.len(), 1);

    let result = core
        .gateway
        .invoke_call(
            InvokeRequest {
                task_id: "task-memory-search".into(),
                call_id: Some("call-memory-search".into()),
                tool_id: "memory.search".into(),
                arguments: json!({"query": "core-search-token"}),
                granted_permissions: HashSet::from(["observe".into()]),
                approval_id: None,
                requested_risk_level: None,
                raw_model_text: None,
            },
            &ExecutionCancel::new(),
        )
        .await;
    assert_eq!(result.status, ExecutionStatus::Succeeded);
    let output = result.output.expect("memory.search çıktısı");
    let found = output["hits"]
        .as_array()
        .unwrap()
        .iter()
        .any(|hit| hit["memory_id"] == "mem-core-1");
    assert!(found);
}

#[test]
fn core_shared_memory_supports_concurrent_reads() {
    let root = temp_root("shared");
    let core = MaratonCore::open_disconnected(&root).unwrap();
    core.with_memory_mut(|engine| {
        engine
            .create_memory(CreateMemory {
                category: "user",
                title: "paylasilan",
                content: "core paylasilan bellek eszamanli okunur shared-core-token",
                tags: &[],
                source: "test",
                confidence: 0.9,
                importance: 80,
                metadata: None,
                memory_id: Some("mem-core-shared"),
                status: "active",
            })
            .map_err(|err| maraton_core::CoreError::Memory(err.to_string()))?;
        Ok(())
    })
    .unwrap();
    let hub = core.shared_memory();
    let barrier = Arc::new(Barrier::new(8));
    let mut handles = Vec::new();
    for _ in 0..8 {
        let hub = Arc::clone(&hub);
        let barrier = Arc::clone(&barrier);
        handles.push(thread::spawn(move || {
            barrier.wait();
            let hits = hub
                .search_memory(SearchMemory {
                    query: Some("shared-core-token"),
                    category: None,
                    tags: None,
                    status: Some("active"),
                    sort_by: "confidence",
                    limit: 8,
                    offset: 0,
                })
                .unwrap();
            assert_eq!(hits.len(), 1);
        }));
    }
    core.with_memory_mut(|engine| {
        engine
            .create_memory(CreateMemory {
                category: "user",
                title: "yazma",
                content: "okuyucular calisirken core writer yazar writer-core-token",
                tags: &[],
                source: "test",
                confidence: 0.9,
                importance: 80,
                metadata: None,
                memory_id: Some("mem-core-writer"),
                status: "active",
            })
            .map_err(|err| maraton_core::CoreError::Memory(err.to_string()))?;
        Ok(())
    })
    .unwrap();
    for handle in handles {
        handle.join().unwrap();
    }
    let seen = core
        .with_memory(|reader| {
            reader
                .get_memory("mem-core-writer", false, false)
                .map_err(|err| maraton_core::CoreError::Memory(err.to_string()))
        })
        .unwrap();
    assert_eq!(seen.memory_id, "mem-core-writer");
}
