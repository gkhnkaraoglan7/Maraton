use crate::engine::MemoryEngine;
use crate::errors::MemoryError;
use crate::models::{MemoryRecord, SearchHit};
use crate::query::{
    foreign_keys_enabled_on, get_memory_history_on, get_memory_readonly, integrity_ok_on,
    journal_mode_on, list_memories_on, memory_exists_on, search_memory_on,
};
use rusqlite::{Connection, OpenFlags};
use std::path::{Path, PathBuf};
#[cfg(test)]
use std::sync::Arc;
use std::sync::{Condvar, Mutex};
use std::time::Duration;

pub const DEFAULT_READER_LIMIT: usize = 8;
const BUSY_TIMEOUT: Duration = Duration::from_millis(5_000);

pub struct MemoryReader<'a> {
    connection: &'a Connection,
}

impl MemoryReader<'_> {
    #[allow(clippy::too_many_arguments)]
    pub fn search_memory(
        &self,
        query: Option<&str>,
        category: Option<&str>,
        tags: Option<&[String]>,
        status: Option<&str>,
        sort_by: &str,
        limit: i64,
        offset: i64,
    ) -> Result<Vec<SearchHit>, MemoryError> {
        search_memory_on(
            self.connection,
            query,
            category,
            tags,
            status,
            sort_by,
            limit,
            offset,
        )
    }

    pub fn get_memory(
        &self,
        memory_id: &str,
        include_deleted: bool,
        touch: bool,
    ) -> Result<MemoryRecord, MemoryError> {
        if touch {
            return Err(MemoryError::storage(
                "salt okunur bellek bağlantısında touch yazması yapılamaz",
            ));
        }
        get_memory_readonly(self.connection, memory_id, include_deleted)
    }

    pub fn list_memories(
        &self,
        category: Option<&str>,
        status: Option<&str>,
        limit: i64,
        offset: i64,
    ) -> Result<Vec<MemoryRecord>, MemoryError> {
        list_memories_on(self.connection, category, status, limit, offset)
    }

    pub fn get_memory_history(&self, memory_id: &str) -> Result<Vec<MemoryRecord>, MemoryError> {
        get_memory_history_on(self.connection, memory_id)
    }

    pub fn memory_exists(&self, memory_id: &str) -> Result<bool, MemoryError> {
        memory_exists_on(self.connection, memory_id)
    }

    pub fn journal_mode(&self) -> Result<String, MemoryError> {
        journal_mode_on(self.connection)
    }

    pub fn integrity_ok(&self) -> Result<bool, MemoryError> {
        integrity_ok_on(self.connection)
    }

    pub fn foreign_keys_enabled(&self) -> Result<bool, MemoryError> {
        foreign_keys_enabled_on(self.connection)
    }
}

struct ReaderPool {
    db_path: PathBuf,
    limit: usize,
    state: Mutex<PoolState>,
    available: Condvar,
    #[cfg(test)]
    open_gate: Mutex<Option<Arc<ReaderOpenGate>>>,
}

#[cfg(test)]
struct ReaderOpenGate {
    started: (Mutex<bool>, Condvar),
    released: (Mutex<bool>, Condvar),
}

#[cfg(test)]
impl ReaderOpenGate {
    fn new() -> Self {
        Self {
            started: (Mutex::new(false), Condvar::new()),
            released: (Mutex::new(false), Condvar::new()),
        }
    }

    fn wait_until_open_started(&self) {
        let mut started = self.started.0.lock().unwrap();
        while !*started {
            started = self.started.1.wait(started).unwrap();
        }
    }

    fn release_open(&self) {
        *self.released.0.lock().unwrap() = true;
        self.released.1.notify_all();
    }

    fn pause_during_open(&self) {
        *self.started.0.lock().unwrap() = true;
        self.started.1.notify_all();
        let mut released = self.released.0.lock().unwrap();
        while !*released {
            released = self.released.1.wait(released).unwrap();
        }
    }
}

struct PoolState {
    idle: Vec<Connection>,
    created: usize,
    closed: bool,
    poisoned: bool,
}

#[cfg(test)]
struct PoolSnapshot {
    created: usize,
    idle: usize,
    closed: bool,
    poisoned: bool,
}

impl ReaderPool {
    fn open(db_path: PathBuf, limit: usize) -> Result<Self, MemoryError> {
        if limit == 0 {
            return Err(MemoryError::validation(
                "okuyucu havuzu limiti sıfır olamaz",
            ));
        }
        Ok(Self {
            db_path,
            limit,
            state: Mutex::new(PoolState {
                idle: Vec::new(),
                created: 0,
                closed: false,
                poisoned: false,
            }),
            available: Condvar::new(),
            #[cfg(test)]
            open_gate: Mutex::new(None),
        })
    }

    #[cfg(test)]
    fn install_open_gate(&self, gate: Arc<ReaderOpenGate>) {
        *self.open_gate.lock().unwrap() = Some(gate);
    }

    #[cfg(test)]
    fn pause_if_gated(&self) {
        let gate = self.open_gate.lock().unwrap().clone();
        if let Some(gate) = gate {
            gate.pause_during_open();
        }
    }

    #[cfg(test)]
    fn idle_count(&self) -> Result<usize, MemoryError> {
        Ok(self.lock_state()?.idle.len())
    }

    #[cfg(test)]
    fn poison_for_test(&self) {
        let _guard = self.state.lock().unwrap();
        panic!("reader pool kilidi test için zehirlendi");
    }

    #[cfg(test)]
    fn snapshot_for_test(&self) -> PoolSnapshot {
        let state = match self.state.lock() {
            Ok(state) => state,
            Err(poisoned) => poisoned.into_inner(),
        };
        PoolSnapshot {
            created: state.created,
            idle: state.idle.len(),
            closed: state.closed,
            poisoned: state.poisoned,
        }
    }

    fn checkout(&self) -> Result<Connection, MemoryError> {
        let mut state = self.lock_state()?;
        loop {
            Self::reject_if_unusable(&state)?;
            if let Some(connection) = state.idle.pop() {
                return Ok(connection);
            }
            if state.created < self.limit {
                state.created += 1;
                drop(state);
                #[cfg(test)]
                self.pause_if_gated();
                return self.finish_created_connection(open_reader_connection(&self.db_path));
            }
            state = match self.available.wait(state) {
                Ok(state) => state,
                Err(poisoned) => {
                    let mut state = poisoned.into_inner();
                    Self::mark_broken(&mut state);
                    self.available.notify_all();
                    return Err(Self::poison_error());
                }
            };
        }
    }

    fn finish_created_connection(
        &self,
        opened: Result<Connection, MemoryError>,
    ) -> Result<Connection, MemoryError> {
        match self.state.lock() {
            Ok(mut state) => {
                if state.closed || state.poisoned {
                    state.created = state.created.saturating_sub(1);
                    self.available.notify_one();
                    drop(opened);
                    return Err(Self::closed_error());
                }
                match opened {
                    Ok(connection) => Ok(connection),
                    Err(err) => {
                        state.created = state.created.saturating_sub(1);
                        self.available.notify_one();
                        Err(err)
                    }
                }
            }
            Err(poisoned) => {
                drop(opened);
                let mut state = poisoned.into_inner();
                Self::mark_broken(&mut state);
                state.created = state.created.saturating_sub(1);
                self.available.notify_all();
                Err(Self::poison_error())
            }
        }
    }

    fn checkin(&self, connection: Connection) {
        match self.state.lock() {
            Ok(mut state) => {
                if state.closed || state.poisoned {
                    state.created = state.created.saturating_sub(1);
                    drop(connection);
                } else {
                    state.idle.push(connection);
                }
                self.available.notify_one();
            }
            Err(poisoned) => {
                drop(connection);
                let mut state = poisoned.into_inner();
                Self::mark_broken(&mut state);
                state.created = state.created.saturating_sub(1);
                self.available.notify_all();
            }
        }
    }

    /// `close()` tamamlandıktan sonra yeni okuma başlatılamaz.
    /// Kapanıştan önce checkout edilmiş bir lease mevcut okumasını bitirebilir;
    /// iade edildiğinde bağlantı havuza dönmez ve `created` azaltılır.
    /// `close()`, bağlantı açma aşamasındaki checkout bitişini beklemez; o checkout
    /// bağlantıyı çağırana vermeden kapanışı görür, bağlantıyı kapatır ve hata döner.
    fn close(&self) -> Result<(), MemoryError> {
        let mut state = self.lock_state()?;
        state.closed = true;
        let drained = state.idle.len();
        state.idle.clear();
        state.created = state.created.saturating_sub(drained);
        self.available.notify_all();
        Ok(())
    }

    fn created(&self) -> Result<usize, MemoryError> {
        Ok(self.lock_state()?.created)
    }

    fn lock_state(&self) -> Result<std::sync::MutexGuard<'_, PoolState>, MemoryError> {
        match self.state.lock() {
            Ok(state) => {
                if state.poisoned {
                    Err(Self::poison_error())
                } else {
                    Ok(state)
                }
            }
            Err(poisoned) => {
                let mut state = poisoned.into_inner();
                Self::mark_broken(&mut state);
                self.available.notify_all();
                Err(Self::poison_error())
            }
        }
    }

    fn reject_if_unusable(state: &PoolState) -> Result<(), MemoryError> {
        if state.poisoned {
            return Err(Self::poison_error());
        }
        if state.closed {
            return Err(Self::closed_error());
        }
        Ok(())
    }

    fn mark_broken(state: &mut PoolState) {
        state.poisoned = true;
        state.closed = true;
        let drained = state.idle.len();
        state.idle.clear();
        state.created = state.created.saturating_sub(drained);
    }

    fn closed_error() -> MemoryError {
        MemoryError::storage("bellek deposu kapatıldı")
    }

    fn poison_error() -> MemoryError {
        MemoryError::storage("okuyucu havuzu kilidi alınamadı")
    }
}

struct ReaderLease<'a> {
    pool: &'a ReaderPool,
    connection: Option<Connection>,
}

impl Drop for ReaderLease<'_> {
    fn drop(&mut self) {
        if let Some(connection) = self.connection.take() {
            self.pool.checkin(connection);
        }
    }
}

pub struct MemoryHub {
    writer: Mutex<Option<MemoryEngine>>,
    pool: ReaderPool,
    reader_limit: usize,
}

impl MemoryHub {
    pub fn open(root: impl AsRef<Path>) -> Result<Self, MemoryError> {
        Self::open_with_reader_limit(root.as_ref(), DEFAULT_READER_LIMIT)
    }

    pub fn open_with_db(root: &Path, db_path: Option<&Path>) -> Result<Self, MemoryError> {
        Self::open_engine(
            MemoryEngine::open_with_db(root, db_path)?,
            DEFAULT_READER_LIMIT,
        )
    }

    pub fn open_with_reader_limit(root: &Path, reader_limit: usize) -> Result<Self, MemoryError> {
        Self::open_engine(MemoryEngine::open(root)?, reader_limit)
    }

    fn open_engine(engine: MemoryEngine, reader_limit: usize) -> Result<Self, MemoryError> {
        let pool = ReaderPool::open(engine.db_path.clone(), reader_limit)?;
        Ok(Self {
            writer: Mutex::new(Some(engine)),
            pool,
            reader_limit,
        })
    }

    pub fn reader_limit(&self) -> usize {
        self.reader_limit
    }

    pub fn open_reader_count(&self) -> usize {
        self.pool.created().unwrap_or(usize::MAX)
    }

    pub fn close(&self) -> Result<(), MemoryError> {
        let pool_result = self.pool.close();
        let mut writer = self.lock_writer()?;
        *writer = None;
        pool_result
    }

    pub fn with_reader<T>(
        &self,
        f: impl FnOnce(&MemoryReader<'_>) -> Result<T, MemoryError>,
    ) -> Result<T, MemoryError> {
        let connection = self.pool.checkout()?;
        let lease = ReaderLease {
            pool: &self.pool,
            connection: Some(connection),
        };
        let connection = lease
            .connection
            .as_ref()
            .ok_or_else(|| MemoryError::storage("okuyucu bağlantısı yok"))?;
        let reader = MemoryReader { connection };
        f(&reader)
    }

    pub fn with_writer<T>(
        &self,
        f: impl FnOnce(&MemoryEngine) -> Result<T, MemoryError>,
    ) -> Result<T, MemoryError> {
        let writer = self.lock_writer()?;
        let engine = writer
            .as_ref()
            .ok_or_else(|| MemoryError::storage("bellek deposu kapatıldı"))?;
        f(engine)
    }

    pub fn with_writer_mut<T>(
        &self,
        f: impl FnOnce(&mut MemoryEngine) -> Result<T, MemoryError>,
    ) -> Result<T, MemoryError> {
        let mut writer = self.lock_writer()?;
        let engine = writer
            .as_mut()
            .ok_or_else(|| MemoryError::storage("bellek deposu kapatıldı"))?;
        f(engine)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn search_memory(
        &self,
        query: Option<&str>,
        category: Option<&str>,
        tags: Option<&[String]>,
        status: Option<&str>,
        sort_by: &str,
        limit: i64,
        offset: i64,
    ) -> Result<Vec<SearchHit>, MemoryError> {
        self.with_reader(|reader| {
            reader.search_memory(query, category, tags, status, sort_by, limit, offset)
        })
    }

    pub fn get_memory(
        &self,
        memory_id: &str,
        include_deleted: bool,
        touch: bool,
    ) -> Result<MemoryRecord, MemoryError> {
        if touch {
            return self.with_writer(|engine| engine.get_memory(memory_id, include_deleted, true));
        }
        self.with_reader(|reader| reader.get_memory(memory_id, include_deleted, false))
    }

    pub fn list_memories(
        &self,
        category: Option<&str>,
        status: Option<&str>,
        limit: i64,
        offset: i64,
    ) -> Result<Vec<MemoryRecord>, MemoryError> {
        self.with_reader(|reader| reader.list_memories(category, status, limit, offset))
    }

    pub fn get_memory_history(&self, memory_id: &str) -> Result<Vec<MemoryRecord>, MemoryError> {
        self.with_reader(|reader| reader.get_memory_history(memory_id))
    }

    pub fn memory_exists(&self, memory_id: &str) -> Result<bool, MemoryError> {
        self.with_reader(|reader| reader.memory_exists(memory_id))
    }

    pub fn journal_mode(&self) -> Result<String, MemoryError> {
        self.with_reader(|reader| reader.journal_mode())
    }

    pub fn integrity_ok(&self) -> Result<bool, MemoryError> {
        self.with_reader(|reader| reader.integrity_ok())
    }

    fn lock_writer(&self) -> Result<std::sync::MutexGuard<'_, Option<MemoryEngine>>, MemoryError> {
        self.writer
            .lock()
            .map_err(|_| MemoryError::storage("bellek yazıcı kilidi alınamadı"))
    }
}

impl Drop for MemoryHub {
    fn drop(&mut self) {
        let _ = self.close();
    }
}

fn open_reader_connection(db_path: &Path) -> Result<Connection, MemoryError> {
    let flags = OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX;
    let connection = Connection::open_with_flags(db_path, flags)
        .map_err(|err| MemoryError::storage(err.to_string()))?;
    connection
        .busy_timeout(BUSY_TIMEOUT)
        .map_err(|err| MemoryError::storage(err.to_string()))?;
    connection
        .execute_batch("PRAGMA query_only = ON; PRAGMA foreign_keys = ON;")
        .map_err(|err| MemoryError::storage(err.to_string()))?;
    Ok(connection)
}

#[cfg(test)]
mod lifecycle_tests {
    use super::*;
    use std::fs;
    use std::sync::{Arc, Barrier};
    use std::thread;

    fn temp_root() -> PathBuf {
        let root = std::env::temp_dir().join(format!(
            "maraton-memory-pool-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(&root).unwrap();
        root
    }

    fn seed(hub: &MemoryHub) {
        hub.with_writer(|engine| {
            engine.create_memory(
                "user",
                "havuz",
                "kapanis yarisi icin kayit pool-lifecycle-token",
                &[],
                "test",
                0.9,
                70,
                None,
                Some("mem-pool-life"),
                "active",
            )
        })
        .unwrap();
    }

    #[test]
    fn checkout_open_close_race_does_not_hand_out_reader() {
        let hub = Arc::new(MemoryHub::open(temp_root()).unwrap());
        seed(hub.as_ref());
        let gate = Arc::new(ReaderOpenGate::new());
        hub.pool.install_open_gate(Arc::clone(&gate));

        let checkout_hub = Arc::clone(&hub);
        let checkout = thread::spawn(move || {
            checkout_hub.with_reader(|reader| reader.get_memory("mem-pool-life", false, false))
        });

        gate.wait_until_open_started();
        assert_eq!(hub.open_reader_count(), 1);
        hub.close().unwrap();
        gate.release_open();

        let result = checkout.join().unwrap();
        assert!(
            result.is_err(),
            "kapanmış havuz yeni okuyucu bağlantısı vermemelidir"
        );
        assert_eq!(hub.open_reader_count(), 0);
        assert_eq!(hub.pool.idle_count().unwrap(), 0);
        assert!(hub
            .search_memory(
                Some("pool-lifecycle-token"),
                None,
                None,
                Some("active"),
                "confidence",
                8,
                0,
            )
            .is_err());
        assert!(hub.get_memory("mem-pool-life", false, false).is_err());
        assert!(hub
            .with_reader(|reader| reader.memory_exists("mem-pool-life"))
            .is_err());
    }

    #[test]
    fn closed_pool_rejects_new_reads_and_reclaims_existing_lease() {
        let hub = Arc::new(MemoryHub::open(temp_root()).unwrap());
        seed(hub.as_ref());
        let started = Arc::new(Barrier::new(2));
        let release = Arc::new(Barrier::new(2));
        let reader_hub = Arc::clone(&hub);
        let started_reader = Arc::clone(&started);
        let release_reader = Arc::clone(&release);
        let reader = thread::spawn(move || {
            reader_hub.with_reader(|reader| {
                started_reader.wait();
                release_reader.wait();
                reader.get_memory("mem-pool-life", false, false)
            })
        });

        started.wait();
        assert_eq!(hub.open_reader_count(), 1);
        hub.close().unwrap();
        assert!(hub
            .with_reader(|reader| reader.get_memory("mem-pool-life", false, false))
            .is_err());
        release.wait();
        let finished = reader.join().unwrap();
        assert!(finished.is_ok());
        assert_eq!(hub.open_reader_count(), 0);
        assert_eq!(hub.pool.idle_count().unwrap(), 0);
    }

    #[test]
    fn poisoned_pool_lock_does_not_silently_recover() {
        let hub = Arc::new(MemoryHub::open(temp_root()).unwrap());
        seed(hub.as_ref());
        let started = Arc::new(Barrier::new(2));
        let release = Arc::new(Barrier::new(2));
        let reader_hub = Arc::clone(&hub);
        let started_reader = Arc::clone(&started);
        let release_reader = Arc::clone(&release);
        let reader = thread::spawn(move || {
            reader_hub.with_reader(|reader| {
                started_reader.wait();
                release_reader.wait();
                reader.get_memory("mem-pool-life", false, false)
            })
        });

        started.wait();
        assert_eq!(hub.open_reader_count(), 1);
        let poison_hub = Arc::clone(&hub);
        let poisoned = thread::spawn(move || {
            poison_hub.pool.poison_for_test();
        });
        assert!(poisoned.join().is_err());
        release.wait();
        let _ = reader.join().unwrap();

        let snapshot = hub.pool.snapshot_for_test();
        assert!(snapshot.closed || snapshot.poisoned);
        assert_eq!(snapshot.created, 0);
        assert_eq!(snapshot.idle, 0);
        assert!(hub
            .search_memory(
                Some("pool-lifecycle-token"),
                None,
                None,
                Some("active"),
                "confidence",
                8,
                0,
            )
            .is_err());
        assert!(hub.get_memory("mem-pool-life", false, false).is_err());
        assert!(hub
            .with_reader(|reader| reader.memory_exists("mem-pool-life"))
            .is_err());
        assert!(hub.pool.checkout().is_err());
    }
}
