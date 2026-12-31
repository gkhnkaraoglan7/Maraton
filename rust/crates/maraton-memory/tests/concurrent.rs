use maraton_memory::{
    CreateMemory, MemoryEngine, MemoryHub, MemoryReader, SearchMemory, UpdateMemory,
};
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Barrier};
use std::thread;
use std::time::Duration;

fn temp_root() -> PathBuf {
    let root = std::env::temp_dir().join(format!(
        "maraton-memory-concurrent-{}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    fs::create_dir_all(&root).unwrap();
    root
}

fn create(
    hub: &MemoryHub,
    title: &str,
    content: &str,
    memory_id: Option<&str>,
) -> maraton_memory::MemoryRecord {
    hub.with_writer(|engine| {
        engine.create_memory(CreateMemory {
            category: "experience",
            title,
            content,
            tags: &[],
            source: "test",
            confidence: 0.9,
            importance: 80,
            metadata: None,
            memory_id,
            status: "active",
        })
    })
    .unwrap()
}

#[test]
fn eight_independent_readers_search_concurrently() {
    let root = temp_root();
    let hub = Arc::new(MemoryHub::open(&root).unwrap());
    create(
        hub.as_ref(),
        "esZamanli okuma",
        "sekiz okuyucu ayni kaydi gormeli concurrent-token-alpha",
        Some("mem-conc-1"),
    );
    let barrier = Arc::new(Barrier::new(8));
    let errors = Arc::new(AtomicUsize::new(0));
    let mut handles = Vec::new();
    for _ in 0..8 {
        let hub = Arc::clone(&hub);
        let barrier = Arc::clone(&barrier);
        let errors = Arc::clone(&errors);
        handles.push(thread::spawn(move || {
            barrier.wait();
            for _ in 0..12 {
                match hub.search_memory(SearchMemory {
                    query: Some("concurrent-token-alpha"),
                    category: Some("experience"),
                    tags: None,
                    status: Some("active"),
                    sort_by: "confidence",
                    limit: 8,
                    offset: 0,
                }) {
                    Ok(hits) if hits.iter().any(|hit| hit.memory_id == "mem-conc-1") => {}
                    _ => {
                        errors.fetch_add(1, Ordering::SeqCst);
                    }
                }
            }
        }));
    }
    for handle in handles {
        handle.join().unwrap();
    }
    assert_eq!(errors.load(Ordering::SeqCst), 0);
}

#[test]
fn concurrent_fts5_searches_do_not_serialize_on_writer() {
    let root = temp_root();
    let hub = Arc::new(MemoryHub::open(&root).unwrap());
    for index in 0..6 {
        create(
            hub.as_ref(),
            &format!("fts kayit {index}"),
            &format!("fts5 eszamanli arama token-{index} ortak-fts-govde"),
            Some(&format!("mem-fts-{index}")),
        );
    }
    let barrier = Arc::new(Barrier::new(8));
    let errors = Arc::new(AtomicUsize::new(0));
    let mut handles = Vec::new();
    for index in 0..8 {
        let hub = Arc::clone(&hub);
        let barrier = Arc::clone(&barrier);
        let errors = Arc::clone(&errors);
        handles.push(thread::spawn(move || {
            barrier.wait();
            let query = format!("token-{}", index % 6);
            match hub.search_memory(SearchMemory {
                query: Some(&query),
                category: Some("experience"),
                tags: None,
                status: Some("active"),
                sort_by: "updated_at",
                limit: 10,
                offset: 0,
            }) {
                Ok(hits) if !hits.is_empty() => {}
                _ => {
                    errors.fetch_add(1, Ordering::SeqCst);
                }
            }
            match hub.search_memory(SearchMemory {
                query: Some("ortak-fts-govde"),
                category: None,
                tags: None,
                status: Some("active"),
                sort_by: "confidence",
                limit: 20,
                offset: 0,
            }) {
                Ok(hits) if hits.len() == 6 => {}
                _ => {
                    errors.fetch_add(1, Ordering::SeqCst);
                }
            }
        }));
    }
    for handle in handles {
        handle.join().unwrap();
    }
    assert_eq!(errors.load(Ordering::SeqCst), 0);
}

#[test]
fn writer_creates_while_readers_run_without_lock_errors() {
    let root = temp_root();
    let hub = Arc::new(MemoryHub::open(&root).unwrap());
    create(
        hub.as_ref(),
        "ilk kayit",
        "okuyucular yazma sirasinda kilit hatasi almamali reader-live",
        Some("mem-live-0"),
    );
    let start = Arc::new(Barrier::new(9));
    let stop = Arc::new(AtomicBool::new(false));
    let lock_errors = Arc::new(AtomicUsize::new(0));
    let other_errors = Arc::new(AtomicUsize::new(0));
    let mut handles = Vec::new();
    for _ in 0..8 {
        let hub = Arc::clone(&hub);
        let start = Arc::clone(&start);
        let stop = Arc::clone(&stop);
        let lock_errors = Arc::clone(&lock_errors);
        let other_errors = Arc::clone(&other_errors);
        handles.push(thread::spawn(move || {
            start.wait();
            while !stop.load(Ordering::SeqCst) {
                match hub.search_memory(SearchMemory {
                    query: Some("reader-live"),
                    category: None,
                    tags: None,
                    status: Some("active"),
                    sort_by: "confidence",
                    limit: 20,
                    offset: 0,
                }) {
                    Ok(_) => {}
                    Err(err) => {
                        let text = err.to_string().to_lowercase();
                        if text.contains("locked")
                            || text.contains("busy")
                            || text.contains("kilit")
                        {
                            lock_errors.fetch_add(1, Ordering::SeqCst);
                        } else {
                            other_errors.fetch_add(1, Ordering::SeqCst);
                        }
                    }
                }
            }
        }));
    }
    start.wait();
    thread::sleep(Duration::from_millis(20));
    for index in 1..=8 {
        create(
            hub.as_ref(),
            &format!("yazma {index}"),
            &format!("writer eszamanli kayit reader-live {index}"),
            Some(&format!("mem-live-{index}")),
        );
    }
    stop.store(true, Ordering::SeqCst);
    for handle in handles {
        handle.join().unwrap();
    }
    assert_eq!(lock_errors.load(Ordering::SeqCst), 0);
    assert_eq!(other_errors.load(Ordering::SeqCst), 0);
}

#[test]
fn writers_are_serialized() {
    let root = temp_root();
    let hub = Arc::new(MemoryHub::open(&root).unwrap());
    let barrier = Arc::new(Barrier::new(8));
    let active = Arc::new(AtomicUsize::new(0));
    let max_active = Arc::new(AtomicUsize::new(0));
    let mut handles = Vec::new();
    for index in 0..8 {
        let hub = Arc::clone(&hub);
        let barrier = Arc::clone(&barrier);
        let active = Arc::clone(&active);
        let max_active = Arc::clone(&max_active);
        handles.push(thread::spawn(move || {
            barrier.wait();
            hub.with_writer(|engine| {
                let current = active.fetch_add(1, Ordering::SeqCst) + 1;
                max_active.fetch_max(current, Ordering::SeqCst);
                thread::sleep(Duration::from_millis(25));
                engine.create_memory(CreateMemory {
                    category: "task",
                    title: &format!("writer {index}"),
                    content: &format!("serialize token {index}"),
                    tags: &[],
                    source: "test",
                    confidence: 0.8,
                    importance: 40,
                    metadata: None,
                    memory_id: Some(&format!("mem-writer-{index}")),
                    status: "active",
                })?;
                active.fetch_sub(1, Ordering::SeqCst);
                Ok(())
            })
            .unwrap();
        }));
    }
    for handle in handles {
        handle.join().unwrap();
    }
    assert_eq!(max_active.load(Ordering::SeqCst), 1);
    for index in 0..8 {
        hub.get_memory(&format!("mem-writer-{index}"), false, false)
            .unwrap();
    }
}

#[test]
fn new_readers_see_committed_writes() {
    let root = temp_root();
    let hub = Arc::new(MemoryHub::open(&root).unwrap());
    create(
        hub.as_ref(),
        "onceki",
        "yazmadan once gorulen kayit before-write-token",
        Some("mem-before"),
    );
    hub.with_writer(|engine| {
        engine.create_memory(CreateMemory {
            category: "user",
            title: "yeni kayit",
            content: "yazma bittikten sonra gorulmeli after-write-token",
            tags: &[],
            source: "test",
            confidence: 0.9,
            importance: 70,
            metadata: None,
            memory_id: Some("mem-after"),
            status: "active",
        })
    })
    .unwrap();
    let barrier = Arc::new(Barrier::new(8));
    let misses = Arc::new(AtomicUsize::new(0));
    let mut handles = Vec::new();
    for _ in 0..8 {
        let hub = Arc::clone(&hub);
        let barrier = Arc::clone(&barrier);
        let misses = Arc::clone(&misses);
        handles.push(thread::spawn(move || {
            barrier.wait();
            let hits = hub
                .search_memory(SearchMemory {
                    query: Some("after-write-token"),
                    category: Some("user"),
                    tags: None,
                    status: Some("active"),
                    sort_by: "confidence",
                    limit: 8,
                    offset: 0,
                })
                .unwrap();
            if !hits.iter().any(|hit| hit.memory_id == "mem-after") {
                misses.fetch_add(1, Ordering::SeqCst);
            }
            hub.get_memory("mem-after", false, false).unwrap();
        }));
    }
    for handle in handles {
        handle.join().unwrap();
    }
    assert_eq!(misses.load(Ordering::SeqCst), 0);
}

#[test]
fn reader_pool_never_exceeds_limit() {
    let root = temp_root();
    let hub = Arc::new(MemoryHub::open_with_reader_limit(&root, 3).unwrap());
    assert_eq!(hub.reader_limit(), 3);
    create(
        hub.as_ref(),
        "havuz",
        "okuyucu havuzu siniri asilmamali pool-token",
        Some("mem-pool"),
    );
    let barrier = Arc::new(Barrier::new(8));
    let in_use = Arc::new(AtomicUsize::new(0));
    let max_in_use = Arc::new(AtomicUsize::new(0));
    let max_open = Arc::new(AtomicUsize::new(0));
    let mut handles = Vec::new();
    for _ in 0..8 {
        let hub = Arc::clone(&hub);
        let barrier = Arc::clone(&barrier);
        let in_use = Arc::clone(&in_use);
        let max_in_use = Arc::clone(&max_in_use);
        let max_open = Arc::clone(&max_open);
        handles.push(thread::spawn(move || {
            barrier.wait();
            hub.with_reader(|reader: &MemoryReader| {
                let current = in_use.fetch_add(1, Ordering::SeqCst) + 1;
                max_in_use.fetch_max(current, Ordering::SeqCst);
                max_open.fetch_max(hub.open_reader_count(), Ordering::SeqCst);
                thread::sleep(Duration::from_millis(40));
                reader.search_memory(SearchMemory {
                    query: Some("pool-token"),
                    category: None,
                    tags: None,
                    status: Some("active"),
                    sort_by: "confidence",
                    limit: 8,
                    offset: 0,
                })?;
                in_use.fetch_sub(1, Ordering::SeqCst);
                Ok(())
            })
            .unwrap();
        }));
    }
    for handle in handles {
        handle.join().unwrap();
    }
    assert!(max_in_use.load(Ordering::SeqCst) <= 3);
    assert!(max_open.load(Ordering::SeqCst) <= 3);
    assert!(hub.open_reader_count() <= 3);
}

#[test]
fn closed_or_broken_connection_is_not_silent_success() {
    let root = temp_root();
    let hub = MemoryHub::open(&root).unwrap();
    create(
        &hub,
        "kapanis",
        "kapanistan sonra bos basari donmemeli close-token",
        Some("mem-close"),
    );
    hub.close().unwrap();
    let search = hub.search_memory(SearchMemory {
        query: Some("close-token"),
        category: None,
        tags: None,
        status: Some("active"),
        sort_by: "confidence",
        limit: 8,
        offset: 0,
    });
    assert!(search.is_err(), "kapanmış bellek araması hata vermelidir");
    let get = hub.get_memory("mem-close", false, false);
    assert!(get.is_err(), "kapanmış bellek okuması hata vermelidir");

    let root = temp_root();
    let hub = MemoryHub::open(&root).unwrap();
    create(
        &hub,
        "bozuk",
        "bozuk baglanti sessizce bos donmemeli broken-token",
        Some("mem-broken"),
    );
    let db_path = root.join("index").join("maraton_memory.sqlite3");
    hub.close().unwrap();
    fs::remove_file(&db_path).unwrap();
    fs::write(&db_path, b"bu bir sqlite dosyasi degil").unwrap();
    let broken = MemoryHub::open(&root);
    assert!(
        broken.is_err(),
        "bozuk veritabanı açılışı başarılı sayılmamalı"
    );
}

#[test]
fn single_writer_process_lock_is_preserved() {
    let root = temp_root();
    let hub = MemoryHub::open(&root).unwrap();
    let second_hub = MemoryHub::open(&root);
    match second_hub {
        Ok(_) => panic!("ikinci MemoryHub yazıcı kilidini almamalı"),
        Err(err) => assert!(err.to_string().contains("yazıcı kilidi alınamadı")),
    }
    let second_engine = MemoryEngine::open(&root);
    match second_engine {
        Ok(_) => panic!("ikinci MemoryEngine yazıcı kilidini almamalı"),
        Err(err) => assert!(err.to_string().contains("yazıcı kilidi alınamadı")),
    }
    drop(hub);
    let reopened = MemoryEngine::open(&root).unwrap();
    assert_eq!(reopened.journal_mode().unwrap().to_lowercase(), "wal");
}

#[test]
fn touch_true_is_a_write_and_readers_stay_read_only() {
    let root = temp_root();
    let hub = MemoryHub::open(&root).unwrap();
    create(
        &hub,
        "dokunma",
        "touch yazma islemi writer uzerinden yapilir touch-token",
        Some("mem-touch"),
    );
    let before = hub.get_memory("mem-touch", false, false).unwrap();
    assert_eq!(before.access_count, 0);
    hub.with_reader(|reader| {
        let err = reader.get_memory("mem-touch", false, true);
        assert!(err.is_err());
        Ok(())
    })
    .unwrap();
    let untouched = hub.get_memory("mem-touch", false, false).unwrap();
    assert_eq!(untouched.access_count, 0);
    let touched = hub.get_memory("mem-touch", false, true).unwrap();
    assert_eq!(touched.access_count, 1);
}

#[test]
fn wal_schema_and_history_survive_reader_pool() {
    let root = temp_root();
    let hub = MemoryHub::open(&root).unwrap();
    let record = create(
        &hub,
        "gecmis",
        "fts5 ve gecmis reader pool ile korunur history-token",
        Some("mem-hist"),
    );
    hub.with_writer(|engine| {
        engine
            .update_memory(UpdateMemory {
                memory_id: &record.memory_id,
                title: Some("gecmis guncel"),
                content: None,
                tags: None,
                source: None,
                confidence: None,
                importance: None,
                metadata: None,
                status: None,
            })
            .map(|_| ())
    })
    .unwrap();
    assert_eq!(hub.journal_mode().unwrap().to_lowercase(), "wal");
    assert!(hub.integrity_ok().unwrap());
    let history = hub.get_memory_history("mem-hist").unwrap();
    assert!(history.len() >= 2);
    let hits = hub
        .search_memory(SearchMemory {
            query: Some("history-token"),
            category: None,
            tags: None,
            status: Some("active"),
            sort_by: "updated_at",
            limit: 8,
            offset: 0,
        })
        .unwrap();
    assert_eq!(hits.len(), 1);
}
