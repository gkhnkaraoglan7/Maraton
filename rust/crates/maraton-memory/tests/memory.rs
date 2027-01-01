use maraton_memory::{
    CreateMemory, ExperienceFailure, MemoryCategory, MemoryEngine, MemoryStatus, SearchMemory,
    UpdateMemory,
};
use serde_json::json;
use std::fs;
use std::path::PathBuf;

fn temp_root() -> PathBuf {
    let root = std::env::temp_dir().join(format!("maraton-memory-{}", uuid_like()));
    fs::create_dir_all(&root).unwrap();
    root
}

fn uuid_like() -> String {
    format!(
        "{}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    )
}

fn create(
    engine: &MemoryEngine,
    category: &str,
    title: &str,
    content: &str,
    memory_id: Option<&str>,
) -> maraton_memory::MemoryRecord {
    engine
        .create_memory(CreateMemory {
            category,
            title,
            content,
            tags: &[],
            source: "test",
            confidence: 0.5,
            importance: 50,
            metadata: None,
            memory_id,
            status: "active",
        })
        .unwrap()
}

#[test]
fn create_all_seven_categories_and_isolation() {
    let root = temp_root();
    let engine = MemoryEngine::open(&root).unwrap();
    let mut ids = Vec::new();
    for category in MemoryCategory::all() {
        let record = engine
            .create_memory(CreateMemory {
                category: category.as_str(),
                title: &format!("{} title", category.as_str()),
                content: &format!("{} content unique", category.as_str()),
                tags: &[category.as_str().to_string()],
                source: "test",
                confidence: 0.5,
                importance: 50,
                metadata: None,
                memory_id: None,
                status: "active",
            })
            .unwrap();
        ids.push(record.memory_id);
        assert_eq!(record.version, 1);
        assert_eq!(record.status, MemoryStatus::Active);
    }
    ids.sort();
    ids.dedup();
    assert_eq!(ids.len(), 7);

    let user = engine
        .create_memory(CreateMemory {
            category: "user",
            title: "dil",
            content: "kullanici turkce ister",
            tags: &["pref".into()],
            source: "test",
            confidence: 0.5,
            importance: 50,
            metadata: None,
            memory_id: None,
            status: "active",
        })
        .unwrap();
    engine
        .create_memory(CreateMemory {
            category: "machine",
            title: "gpu",
            content: "rtx 4050 laptop",
            tags: &["hw".into()],
            source: "test",
            confidence: 0.5,
            importance: 50,
            metadata: None,
            memory_id: None,
            status: "active",
        })
        .unwrap();
    let user_hits = engine
        .search_memory(SearchMemory {
            query: Some("turkce"),
            category: Some("user"),
            tags: None,
            status: Some("active"),
            sort_by: "updated_at",
            limit: 20,
            offset: 0,
        })
        .unwrap();
    let machine_hits = engine
        .search_memory(SearchMemory {
            query: Some("turkce"),
            category: Some("machine"),
            tags: None,
            status: Some("active"),
            sort_by: "updated_at",
            limit: 20,
            offset: 0,
        })
        .unwrap();
    assert_eq!(user_hits[0].memory_id, user.memory_id);
    assert!(machine_hits.is_empty());
}

#[test]
fn update_history_rollback_archive_delete_restore() {
    let engine = MemoryEngine::open(temp_root()).unwrap();
    let created = create(&engine, "project", "mimari", "tek karar merkezi", None);
    let updated = engine
        .update_memory(UpdateMemory {
            memory_id: &created.memory_id,
            title: None,
            content: Some("tek karar merkezi ve gateway"),
            tags: None,
            source: None,
            confidence: None,
            importance: None,
            metadata: None,
            status: None,
        })
        .unwrap();
    assert_eq!(updated.version, 2);
    let history = engine.get_memory_history(&created.memory_id).unwrap();
    assert_eq!(
        history.iter().map(|item| item.version).collect::<Vec<_>>(),
        vec![1, 2]
    );
    let rolled = engine.rollback_memory(&created.memory_id, 1).unwrap();
    assert_eq!(rolled.version, 3);
    assert_eq!(rolled.content, "tek karar merkezi");

    let tool = create(&engine, "tool", "registry", "arac kaydi", None);
    assert_eq!(
        engine.archive_memory(&tool.memory_id).unwrap().status,
        MemoryStatus::Archived
    );
    assert_eq!(
        engine.delete_memory(&tool.memory_id).unwrap().status,
        MemoryStatus::Deleted
    );
    assert!(engine.get_memory(&tool.memory_id, false, true).is_err());
    assert_eq!(
        engine.restore_memory(&tool.memory_id).unwrap().status,
        MemoryStatus::Active
    );
}

#[test]
fn persistence_reopen_and_sqlite_pragmas() {
    let root = temp_root();
    let engine = MemoryEngine::open(&root).unwrap();
    let record = create(&engine, "user", "kalici", "yeniden acilis", None);
    assert!(engine.integrity_ok().unwrap());
    assert_eq!(engine.journal_mode().unwrap().to_lowercase(), "wal");
    assert!(engine.foreign_keys_enabled().unwrap());
    drop(engine);
    let reopened = MemoryEngine::open(&root).unwrap();
    let loaded = reopened
        .get_memory(&record.memory_id, false, false)
        .unwrap();
    assert_eq!(loaded.content, "yeniden acilis");
}

#[test]
fn invalid_fields_and_duplicate_id() {
    let engine = MemoryEngine::open(temp_root()).unwrap();
    assert!(engine
        .create_memory(CreateMemory {
            category: "user",
            title: "a",
            content: "b",
            tags: &[],
            source: "test",
            confidence: 1.5,
            importance: 50,
            metadata: None,
            memory_id: None,
            status: "active"
        })
        .is_err());
    assert!(engine
        .create_memory(CreateMemory {
            category: "user",
            title: "a",
            content: "b",
            tags: &[],
            source: "test",
            confidence: 0.5,
            importance: 101,
            metadata: None,
            memory_id: None,
            status: "active"
        })
        .is_err());
    assert!(engine
        .create_memory(CreateMemory {
            category: "user",
            title: "a",
            content: "b",
            tags: &[],
            source: "test",
            confidence: 0.5,
            importance: 50,
            metadata: None,
            memory_id: None,
            status: "retired"
        })
        .is_err());
    assert!(engine
        .create_memory(CreateMemory {
            category: "other",
            title: "a",
            content: "b",
            tags: &[],
            source: "test",
            confidence: 0.5,
            importance: 50,
            metadata: None,
            memory_id: None,
            status: "active"
        })
        .is_err());
    assert!(engine
        .create_memory(CreateMemory {
            category: "user",
            title: " ",
            content: "b",
            tags: &[],
            source: "test",
            confidence: 0.5,
            importance: 50,
            metadata: None,
            memory_id: None,
            status: "active"
        })
        .is_err());
    create(&engine, "user", "bir", "kayit", Some("mem-fixed-1"));
    assert!(engine
        .create_memory(CreateMemory {
            category: "machine",
            title: "iki",
            content: "kayit",
            tags: &[],
            source: "test",
            confidence: 0.5,
            importance: 50,
            metadata: None,
            memory_id: Some("mem-fixed-1"),
            status: "active"
        })
        .is_err());
}

#[test]
fn fts5_filters_pagination_and_export_import() {
    let root = temp_root();
    let engine = MemoryEngine::open(&root).unwrap();
    engine
        .create_memory(CreateMemory {
            category: "experience",
            title: "fts bir",
            content: "sqlite fts5 arama ornegi",
            tags: &["fts".into(), "search".into()],
            source: "test",
            confidence: 0.5,
            importance: 80,
            metadata: None,
            memory_id: None,
            status: "active",
        })
        .unwrap();
    engine
        .create_memory(CreateMemory {
            category: "experience",
            title: "fts iki",
            content: "sqlite fts5 ikinci kayit",
            tags: &["fts".into()],
            source: "test",
            confidence: 0.5,
            importance: 40,
            metadata: None,
            memory_id: None,
            status: "active",
        })
        .unwrap();
    engine
        .create_memory(CreateMemory {
            category: "user",
            title: "baska",
            content: "sqlite fts5 kullanici",
            tags: &["fts".into()],
            source: "test",
            confidence: 0.5,
            importance: 50,
            metadata: None,
            memory_id: None,
            status: "active",
        })
        .unwrap();
    let hits = engine
        .search_memory(SearchMemory {
            query: Some("fts5"),
            category: Some("experience"),
            tags: Some(&["search".into()]),
            status: Some("active"),
            sort_by: "updated_at",
            limit: 20,
            offset: 0,
        })
        .unwrap();
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].title, "fts bir");
    assert!(hits[0].summary.chars().count() <= 240);
    let page = engine
        .search_memory(SearchMemory {
            query: Some("fts5"),
            category: Some("experience"),
            tags: None,
            status: Some("active"),
            sort_by: "updated_at",
            limit: 1,
            offset: 0,
        })
        .unwrap();
    let page2 = engine
        .search_memory(SearchMemory {
            query: Some("fts5"),
            category: Some("experience"),
            tags: None,
            status: Some("active"),
            sort_by: "updated_at",
            limit: 1,
            offset: 1,
        })
        .unwrap();
    assert_eq!(page.len(), 1);
    assert_eq!(page2.len(), 1);
    assert_ne!(page[0].memory_id, page2[0].memory_id);
    let ranked = engine
        .search_memory(SearchMemory {
            query: Some("fts5"),
            category: Some("experience"),
            tags: None,
            status: Some("active"),
            sort_by: "importance",
            limit: 20,
            offset: 0,
        })
        .unwrap();
    assert!(ranked[0].importance >= ranked[1].importance);

    create(&engine, "machine", "gpu", "yerel vram", None);
    let document = engine
        .export_memories(&root.join("out.json"), None, Some(&root))
        .unwrap();
    let categories: Vec<_> = document["records"]
        .as_array()
        .unwrap()
        .iter()
        .map(|item| item["category"].as_str().unwrap().to_string())
        .collect();
    assert!(categories.iter().any(|item| item == "user"));
    assert!(!categories.iter().any(|item| item == "machine"));
    assert_eq!(document["schema_version"], "maraton-memory-export-v1");
}

#[test]
fn import_dry_run_conflict_corrupt_and_hash() {
    let source_root = temp_root();
    let source = MemoryEngine::open(&source_root).unwrap();
    create(
        &source,
        "project",
        "hedef",
        "faz 5 bellek",
        Some("mem-proj-1"),
    );
    source
        .export_memories(&source_root.join("pack.json"), None, Some(&source_root))
        .unwrap();

    let target_root = temp_root();
    let target = MemoryEngine::open(&target_root).unwrap();
    fs::copy(source_root.join("pack.json"), target_root.join("pack.json")).unwrap();
    let dry = target
        .import_memories(&target_root.join("pack.json"), true, Some(&target_root))
        .unwrap();
    assert!(dry.dry_run);
    assert_eq!(dry.imported, vec!["mem-proj-1".to_string()]);
    assert!(target
        .list_memories(Some("project"), Some("active"), 50, 0)
        .unwrap()
        .is_empty());
    let done = target
        .import_memories(&target_root.join("pack.json"), false, Some(&target_root))
        .unwrap();
    assert_eq!(done.imported, vec!["mem-proj-1".to_string()]);
    let again = target
        .import_memories(&target_root.join("pack.json"), false, Some(&target_root))
        .unwrap();
    assert_eq!(again.conflicts, vec!["mem-proj-1".to_string()]);
    assert_eq!(
        target
            .get_memory("mem-proj-1", false, false)
            .unwrap()
            .content,
        "faz 5 bellek"
    );

    fs::write(target_root.join("bad.json"), "{not-json").unwrap();
    assert!(target
        .import_memories(&target_root.join("bad.json"), false, Some(&target_root))
        .unwrap_err()
        .to_string()
        .contains("JSON"));
    let mut document = target
        .export_memories(&target_root.join("good.json"), None, Some(&target_root))
        .unwrap();
    document["manifest"]["sha256"] = json!("0".repeat(64));
    fs::write(
        target_root.join("tampered.json"),
        serde_json::to_string(&document).unwrap(),
    )
    .unwrap();
    assert!(target
        .import_memories(
            &target_root.join("tampered.json"),
            false,
            Some(&target_root)
        )
        .unwrap_err()
        .to_string()
        .contains("SHA-256"));
}

#[test]
fn security_path_sql_and_secrets() {
    let root = temp_root();
    let engine = MemoryEngine::open(&root).unwrap();
    assert!(engine
        .export_memories(&root.join("..").join("escape.json"), None, Some(&root))
        .unwrap_err()
        .to_string()
        .contains("traversal"));
    let record = create(
        &engine,
        "user",
        "guvenli",
        "parametreli sorgu",
        Some("mem-safe-1"),
    );
    let hits = engine
        .search_memory(SearchMemory {
            query: Some("'; DROP TABLE memories; --"),
            category: None,
            tags: None,
            status: Some("active"),
            sort_by: "updated_at",
            limit: 20,
            offset: 0,
        })
        .unwrap();
    assert!(hits.is_empty() || hits.iter().all(|hit| hit.memory_id != "missing"));
    assert_eq!(
        engine
            .get_memory(&record.memory_id, false, false)
            .unwrap()
            .title,
        "guvenli"
    );
    assert!(engine
        .create_memory(CreateMemory {
            category: "user",
            title: "hesap",
            content: "password=super-secret-value",
            tags: &[],
            source: "test",
            confidence: 0.5,
            importance: 50,
            metadata: None,
            memory_id: None,
            status: "active"
        })
        .is_err());
    let uncertain = engine
        .create_memory(CreateMemory {
            category: "user",
            title: "not",
            content: "kullanici password alanini sonra dolduracak",
            tags: &[],
            source: "test",
            confidence: 0.5,
            importance: 50,
            metadata: None,
            memory_id: None,
            status: "active",
        })
        .unwrap();
    assert_eq!(uncertain.metadata["sensitivity"], "uncertain");
}

#[test]
fn skill_lifecycle_and_experience_not_skill() {
    let engine = MemoryEngine::open(temp_root()).unwrap();
    let skill = engine
        .create_memory(CreateMemory {
            category: "skill",
            title: "hash dogrulama",
            content: "dosya hash kontrolu",
            tags: &[],
            source: "test",
            confidence: 0.5,
            importance: 50,
            metadata: Some(&json!({"skill_lifecycle": "candidate"})),
            memory_id: None,
            status: "active",
        })
        .unwrap();
    assert!(engine
        .transition_skill(&skill.memory_id, "active", None)
        .is_err());
    engine
        .transition_skill(&skill.memory_id, "testing", None)
        .unwrap();
    assert!(engine
        .transition_skill(&skill.memory_id, "verified", None)
        .is_err());
    engine
        .transition_skill(&skill.memory_id, "verified", Some("unit-test-pass"))
        .unwrap();
    let active = engine
        .transition_skill(&skill.memory_id, "active", None)
        .unwrap();
    assert_eq!(active.metadata["skill_lifecycle"], "active");

    let failure = engine
        .record_experience_failure(ExperienceFailure {
            title: "gateway denemesi",
            error: "timeout",
            tools_used: &["observe.status".into()],
            cause: "yanlis varsayim",
            attempted_solution: "yeniden dene",
            outcome: "basarisiz",
            lesson: "once durumu dogrula",
            source: "task",
        })
        .unwrap();
    let success = engine
        .record_experience_success(
            "hash kontrolu",
            "sha256",
            "digest eslesti",
            "proje ici dosya",
            "task",
        )
        .unwrap();
    assert_eq!(failure.metadata["verified_skill"], false);
    assert_eq!(success.metadata["verified_skill"], false);
    assert!(engine
        .list_memories(Some("skill"), Some("active"), 50, 0)
        .unwrap()
        .iter()
        .all(|item| item.memory_id == skill.memory_id));
}

fn python_src_dir() -> PathBuf {
    let manifest = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    for ancestor in manifest.ancestors() {
        let candidate = ancestor.join("src");
        if candidate
            .join("maraton")
            .join("memory")
            .join("engine.py")
            .is_file()
        {
            return candidate;
        }
    }
    panic!(
        "Python kaynak dizini bulunamadı; CARGO_MANIFEST_DIR={}",
        manifest.display()
    );
}

#[test]
fn python_database_roundtrip_read() {
    let root = temp_root();
    let db = root.join("index").join("maraton_memory.sqlite3");
    fs::create_dir_all(db.parent().unwrap()).unwrap();
    let src_dir = python_src_dir();
    let output = std::process::Command::new("python3")
        .env("PYTHONPATH", &src_dir)
        .arg("-c")
        .arg(format!(
            "import sys\n\
             sys.path.insert(0, r'{src}')\n\
             from maraton.memory.engine import MemoryEngine\n\
             e=MemoryEngine(root=r'{root}')\n\
             e.create_memory(category='user', title='python', content='rustokuma', memory_id='mem-py-1')\n\
             e.close()\n",
            src = src_dir.display(),
            root = root.display()
        ))
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "python bellek yazımı başarısız: src={} status={:?} stdout={} stderr={}",
        src_dir.display(),
        output.status.code(),
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    let engine = MemoryEngine::open_with_db(&root, Some(&db)).unwrap();
    let loaded = engine.get_memory("mem-py-1", false, false).unwrap();
    assert_eq!(loaded.content, "rustokuma");
    let hits = engine
        .search_memory(SearchMemory {
            query: Some("rustokuma"),
            category: Some("user"),
            tags: None,
            status: Some("active"),
            sort_by: "updated_at",
            limit: 10,
            offset: 0,
        })
        .unwrap();
    assert_eq!(hits.len(), 1);
}
