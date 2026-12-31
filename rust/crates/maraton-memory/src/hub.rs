use crate::engine::MemoryEngine;
use crate::errors::MemoryError;
use crate::models::{MemoryRecord, SearchHit};
use crate::query::{
    foreign_keys_enabled_on, get_memory_history_on, get_memory_readonly, integrity_ok_on,
    journal_mode_on, list_memories_on, memory_exists_on, search_memory_on,
};
use rusqlite::{Connection, OpenFlags};
use std::path::{Path, PathBuf};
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
}

struct PoolState {
    idle: Vec<Connection>,
    created: usize,
    closed: bool,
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
            }),
            available: Condvar::new(),
        })
    }

    fn checkout(&self) -> Result<Connection, MemoryError> {
        let mut state = self.lock_state()?;
        loop {
            if state.closed {
                return Err(MemoryError::storage("bellek deposu kapatıldı"));
            }
            if let Some(connection) = state.idle.pop() {
                return Ok(connection);
            }
            if state.created < self.limit {
                state.created += 1;
                drop(state);
                match open_reader_connection(&self.db_path) {
                    Ok(connection) => return Ok(connection),
                    Err(err) => {
                        let mut state = self.lock_state()?;
                        state.created = state.created.saturating_sub(1);
                        self.available.notify_one();
                        return Err(err);
                    }
                }
            }
            state = self
                .available
                .wait(state)
                .map_err(|_| MemoryError::storage("okuyucu havuzu kilidi alınamadı"))?;
        }
    }

    fn checkin(&self, connection: Connection) {
        let mut state = match self.state.lock() {
            Ok(state) => state,
            Err(poisoned) => poisoned.into_inner(),
        };
        if state.closed {
            state.created = state.created.saturating_sub(1);
            drop(connection);
        } else {
            state.idle.push(connection);
        }
        self.available.notify_one();
    }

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
        self.state
            .lock()
            .map_err(|_| MemoryError::storage("okuyucu havuzu kilidi alınamadı"))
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
        self.pool.close()?;
        let mut writer = self.lock_writer()?;
        *writer = None;
        Ok(())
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
