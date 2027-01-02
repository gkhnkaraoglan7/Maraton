use crate::errors::MemoryError;
use crate::models::{
    CreateMemory, ExperienceFailure, MemoryCategory, MemoryRecord, MemoryStatus, SearchHit,
    SearchMemory, SkillLifecycle, UpdateMemory,
};
use crate::query::{
    foreign_keys_enabled_on, get_memory_history_on, get_memory_readonly, integrity_ok_on,
    journal_mode_on, list_memories_on, load_record, memory_exists_on, search_memory_on,
    snapshot_to_record,
};
use crate::schema::apply_migrations;
use crate::validation::{
    reject_confirmed_secrets, require_category, require_confidence, require_importance,
    require_memory_id, require_metadata, require_skill_lifecycle, require_status, require_tags,
    require_text, utc_now, MAX_CONTENT, MAX_TITLE,
};
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Value};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;
use uuid::Uuid;

const BUSY_TIMEOUT: Duration = Duration::from_millis(5_000);

pub struct MemoryEngine {
    pub root: PathBuf,
    pub db_path: PathBuf,
    connection: Connection,
    lock_file: fs::File,
}

impl MemoryEngine {
    pub fn open(root: impl AsRef<Path>) -> Result<Self, MemoryError> {
        Self::open_with_db(root.as_ref(), None)
    }

    pub fn open_with_db(root: &Path, db_path: Option<&Path>) -> Result<Self, MemoryError> {
        let root = root.to_path_buf();
        let db_path = db_path
            .map(Path::to_path_buf)
            .unwrap_or_else(|| root.join("index").join("maraton_memory.sqlite3"));
        ensure_layout(&root)?;
        let lock_file = acquire_writer_lock(&root)?;
        let connection =
            Connection::open(&db_path).map_err(|err| MemoryError::storage(err.to_string()))?;
        connection
            .busy_timeout(BUSY_TIMEOUT)
            .map_err(|err| MemoryError::storage(err.to_string()))?;
        apply_migrations(&connection)?;
        Ok(Self {
            root,
            db_path,
            connection,
            lock_file,
        })
    }

    pub fn create_memory(&self, request: CreateMemory<'_>) -> Result<MemoryRecord, MemoryError> {
        let CreateMemory {
            category,
            title,
            content,
            tags,
            source,
            confidence,
            importance,
            metadata,
            memory_id,
            status,
        } = request;
        let parsed_category = require_category(category)?;
        let parsed_status = require_status(status)?;
        let record_id =
            require_memory_id(memory_id.unwrap_or(&format!("mem-{}", Uuid::new_v4().simple())))?;
        let clean_title = require_text(title, "title", MAX_TITLE)?;
        let clean_content = require_text(content, "content", MAX_CONTENT)?;
        let clean_tags = require_tags(tags)?;
        let clean_source = require_text(source, "source", 120)?;
        let clean_confidence = require_confidence(confidence)?;
        let clean_importance = require_importance(importance)?;
        let mut clean_metadata = require_metadata(metadata)?;
        let metadata_text = serde_json::to_string(&clean_metadata).unwrap_or_default();
        let finding = reject_confirmed_secrets(&[&clean_title, &clean_content, &metadata_text])?;
        if finding == Some("uncertain") {
            if let Some(map) = clean_metadata.as_object_mut() {
                map.entry("sensitivity")
                    .or_insert(Value::String("uncertain".into()));
            }
        }
        if parsed_category == MemoryCategory::Skill {
            let lifecycle = clean_metadata
                .get("skill_lifecycle")
                .and_then(Value::as_str)
                .unwrap_or(SkillLifecycle::Candidate.as_str());
            let parsed_lifecycle = require_skill_lifecycle(lifecycle)?;
            if parsed_lifecycle == SkillLifecycle::Active {
                return Err(MemoryError::validation(
                    "test edilmemiş skill active olamaz",
                ));
            }
            if let Some(map) = clean_metadata.as_object_mut() {
                map.insert(
                    "skill_lifecycle".into(),
                    Value::String(parsed_lifecycle.as_str().into()),
                );
            }
        }
        let now = utc_now();
        let record = MemoryRecord {
            memory_id: record_id,
            category: parsed_category,
            title: clean_title,
            content: clean_content,
            tags: clean_tags,
            source: clean_source,
            confidence: clean_confidence,
            created_at: now.clone(),
            updated_at: now.clone(),
            last_accessed_at: now,
            access_count: 0,
            importance: clean_importance,
            status: parsed_status,
            version: 1,
            metadata: clean_metadata,
        };
        let tx = self
            .connection
            .unchecked_transaction()
            .map_err(|err| MemoryError::storage(err.to_string()))?;
        if let Err(err) = insert_record(&tx, &record) {
            if err.to_string().contains("UNIQUE") {
                return Err(MemoryError::validation("memory_id zaten var"));
            }
            return Err(MemoryError::storage(err.to_string()));
        }
        store_version(&tx, &record)?;
        upsert_fts(&tx, &record)?;
        tx.commit()
            .map_err(|err| MemoryError::storage(err.to_string()))?;
        Ok(record)
    }

    pub fn get_memory(
        &self,
        memory_id: &str,
        include_deleted: bool,
        touch: bool,
    ) -> Result<MemoryRecord, MemoryError> {
        let mut record = get_memory_readonly(&self.connection, memory_id, include_deleted)?;
        if touch {
            let now = utc_now();
            self.connection
                .execute(
                    "UPDATE memories SET last_accessed_at = ?1, access_count = access_count + 1 WHERE memory_id = ?2",
                    params![now, record.memory_id],
                )
                .map_err(|err| MemoryError::storage(err.to_string()))?;
            record = load_record(&self.connection, &record.memory_id)?;
        }
        Ok(record)
    }

    pub fn update_memory(&self, request: UpdateMemory<'_>) -> Result<MemoryRecord, MemoryError> {
        let UpdateMemory {
            memory_id,
            title,
            content,
            tags,
            source,
            confidence,
            importance,
            metadata,
            status,
        } = request;
        let current = self.get_memory(memory_id, true, false)?;
        if current.status == MemoryStatus::Deleted {
            return Err(MemoryError::validation("silinmiş kayıt güncellenemez"));
        }
        let mut new_metadata = require_metadata(metadata.or(Some(&current.metadata)))?;
        if current.category == MemoryCategory::Skill {
            let old_life = current
                .metadata
                .get("skill_lifecycle")
                .and_then(Value::as_str)
                .unwrap_or(SkillLifecycle::Candidate.as_str());
            let new_life = new_metadata
                .get("skill_lifecycle")
                .and_then(Value::as_str)
                .unwrap_or(old_life);
            if new_life != old_life {
                return Err(MemoryError::validation(
                    "skill yaşam döngüsü transition_skill ile değişir",
                ));
            }
            if let Some(map) = new_metadata.as_object_mut() {
                map.insert("skill_lifecycle".into(), Value::String(old_life.into()));
            }
        }
        let content_changed = content
            .map(|value| value != current.content.as_str())
            .unwrap_or(false);
        if current.category == MemoryCategory::Skill && content_changed {
            let life = current
                .metadata
                .get("skill_lifecycle")
                .and_then(Value::as_str)
                .unwrap_or(SkillLifecycle::Candidate.as_str());
            if matches!(life, "verified" | "active") {
                return Err(MemoryError::validation(
                    "doğrulanmış skill içeriği değiştirilemez",
                ));
            }
            if let Some(map) = new_metadata.as_object_mut() {
                map.insert(
                    "skill_lifecycle".into(),
                    Value::String(SkillLifecycle::Candidate.as_str().into()),
                );
                map.remove("test_evidence");
            }
        }
        let mut updated = MemoryRecord {
            memory_id: current.memory_id.clone(),
            category: current.category,
            title: match title {
                Some(value) => require_text(value, "title", MAX_TITLE)?,
                None => current.title.clone(),
            },
            content: match content {
                Some(value) => require_text(value, "content", MAX_CONTENT)?,
                None => current.content.clone(),
            },
            tags: match tags {
                Some(value) => require_tags(value)?,
                None => current.tags.clone(),
            },
            source: match source {
                Some(value) => require_text(value, "source", 120)?,
                None => current.source.clone(),
            },
            confidence: match confidence {
                Some(value) => require_confidence(value)?,
                None => current.confidence,
            },
            created_at: current.created_at.clone(),
            updated_at: utc_now(),
            last_accessed_at: current.last_accessed_at.clone(),
            access_count: current.access_count,
            importance: match importance {
                Some(value) => require_importance(value)?,
                None => current.importance,
            },
            status: match status {
                Some(value) => require_status(value)?,
                None => current.status,
            },
            version: current.version + 1,
            metadata: new_metadata,
        };
        let metadata_text = serde_json::to_string(&updated.metadata).unwrap_or_default();
        let finding =
            reject_confirmed_secrets(&[&updated.title, &updated.content, &metadata_text])?;
        if finding == Some("uncertain") {
            if let Some(map) = updated.metadata.as_object_mut() {
                map.entry("sensitivity")
                    .or_insert(Value::String("uncertain".into()));
            }
        }
        let tx = self
            .connection
            .unchecked_transaction()
            .map_err(|err| MemoryError::storage(err.to_string()))?;
        store_version(&tx, &current)?;
        update_record(&tx, &updated)?;
        upsert_fts(&tx, &updated)?;
        tx.commit()
            .map_err(|err| MemoryError::storage(err.to_string()))?;
        Ok(updated)
    }

    pub fn archive_memory(&self, memory_id: &str) -> Result<MemoryRecord, MemoryError> {
        self.update_memory(UpdateMemory {
            memory_id,
            title: None,
            content: None,
            tags: None,
            source: None,
            confidence: None,
            importance: None,
            metadata: None,
            status: Some("archived"),
        })
    }

    pub fn restore_memory(&self, memory_id: &str) -> Result<MemoryRecord, MemoryError> {
        let current = self.get_memory(memory_id, true, false)?;
        if current.status == MemoryStatus::Active {
            return Ok(current);
        }
        let restored = MemoryRecord {
            status: MemoryStatus::Active,
            version: current.version + 1,
            updated_at: utc_now(),
            ..current.clone()
        };
        let tx = self
            .connection
            .unchecked_transaction()
            .map_err(|err| MemoryError::storage(err.to_string()))?;
        store_version(&tx, &current)?;
        update_record(&tx, &restored)?;
        upsert_fts(&tx, &restored)?;
        tx.commit()
            .map_err(|err| MemoryError::storage(err.to_string()))?;
        Ok(restored)
    }

    pub fn delete_memory(&self, memory_id: &str) -> Result<MemoryRecord, MemoryError> {
        let current = self.get_memory(memory_id, true, false)?;
        if current.status == MemoryStatus::Deleted {
            return Ok(current);
        }
        let deleted = MemoryRecord {
            status: MemoryStatus::Deleted,
            version: current.version + 1,
            updated_at: utc_now(),
            ..current.clone()
        };
        let tx = self
            .connection
            .unchecked_transaction()
            .map_err(|err| MemoryError::storage(err.to_string()))?;
        store_version(&tx, &current)?;
        update_record(&tx, &deleted)?;
        tx.execute(
            "DELETE FROM memories_fts WHERE memory_id = ?1",
            params![current.memory_id],
        )
        .map_err(|err| MemoryError::storage(err.to_string()))?;
        tx.commit()
            .map_err(|err| MemoryError::storage(err.to_string()))?;
        Ok(deleted)
    }

    pub fn search_memory(&self, request: SearchMemory<'_>) -> Result<Vec<SearchHit>, MemoryError> {
        search_memory_on(&self.connection, request)
    }

    pub fn list_memories(
        &self,
        category: Option<&str>,
        status: Option<&str>,
        limit: i64,
        offset: i64,
    ) -> Result<Vec<MemoryRecord>, MemoryError> {
        list_memories_on(&self.connection, category, status, limit, offset)
    }

    pub fn get_memory_history(&self, memory_id: &str) -> Result<Vec<MemoryRecord>, MemoryError> {
        get_memory_history_on(&self.connection, memory_id)
    }

    pub fn rollback_memory(
        &self,
        memory_id: &str,
        version: i64,
    ) -> Result<MemoryRecord, MemoryError> {
        if version < 1 {
            return Err(MemoryError::validation("geçersiz version"));
        }
        let current = self.get_memory(memory_id, true, false)?;
        let snapshot_json: Option<String> = self
            .connection
            .query_row(
                "SELECT snapshot_json FROM memory_versions WHERE memory_id = ?1 AND version = ?2",
                params![current.memory_id, version],
                |row| row.get(0),
            )
            .optional()
            .map_err(|err| MemoryError::storage(err.to_string()))?;
        let Some(snapshot_json) = snapshot_json else {
            return Err(MemoryError::not_found(format!("{memory_id}@{version}")));
        };
        let payload: Value = serde_json::from_str(&snapshot_json)
            .map_err(|err| MemoryError::storage(err.to_string()))?;
        let snapshot = snapshot_to_record(&payload)?;
        let restored = MemoryRecord {
            memory_id: current.memory_id.clone(),
            category: current.category,
            title: snapshot.title,
            content: snapshot.content,
            tags: snapshot.tags,
            source: snapshot.source,
            confidence: snapshot.confidence,
            created_at: current.created_at.clone(),
            updated_at: utc_now(),
            last_accessed_at: current.last_accessed_at.clone(),
            access_count: current.access_count,
            importance: snapshot.importance,
            status: snapshot.status,
            version: current.version + 1,
            metadata: snapshot.metadata,
        };
        let tx = self
            .connection
            .unchecked_transaction()
            .map_err(|err| MemoryError::storage(err.to_string()))?;
        store_version(&tx, &current)?;
        update_record(&tx, &restored)?;
        if restored.status == MemoryStatus::Deleted {
            tx.execute(
                "DELETE FROM memories_fts WHERE memory_id = ?1",
                params![restored.memory_id],
            )
            .map_err(|err| MemoryError::storage(err.to_string()))?;
        } else {
            upsert_fts(&tx, &restored)?;
        }
        tx.commit()
            .map_err(|err| MemoryError::storage(err.to_string()))?;
        Ok(restored)
    }

    pub fn transition_skill(
        &self,
        memory_id: &str,
        new_state: &str,
        evidence: Option<&str>,
    ) -> Result<MemoryRecord, MemoryError> {
        let current = self.get_memory(memory_id, false, false)?;
        if current.category != MemoryCategory::Skill {
            return Err(MemoryError::validation("kayıt skill değil"));
        }
        let target = require_skill_lifecycle(new_state)?;
        let present = require_skill_lifecycle(
            current
                .metadata
                .get("skill_lifecycle")
                .and_then(Value::as_str)
                .unwrap_or("candidate"),
        )?;
        if target == SkillLifecycle::Active && present != SkillLifecycle::Verified {
            return Err(MemoryError::validation(
                "test edilmemiş skill active olamaz",
            ));
        }
        if !allowed_transition(present, target) {
            return Err(MemoryError::validation("geçersiz skill geçişi"));
        }
        if target == SkillLifecycle::Verified
            && evidence.is_none()
            && current.metadata.get("test_evidence").is_none()
        {
            return Err(MemoryError::validation("verified için test kanıtı gerekir"));
        }
        let mut metadata = current.metadata.clone();
        if let Some(map) = metadata.as_object_mut() {
            map.insert(
                "skill_lifecycle".into(),
                Value::String(target.as_str().into()),
            );
            if let Some(evidence) = evidence {
                map.insert("test_evidence".into(), Value::String(evidence.into()));
            }
        }
        let updated = MemoryRecord {
            updated_at: utc_now(),
            version: current.version + 1,
            metadata,
            ..current.clone()
        };
        let tx = self
            .connection
            .unchecked_transaction()
            .map_err(|err| MemoryError::storage(err.to_string()))?;
        store_version(&tx, &current)?;
        update_record(&tx, &updated)?;
        upsert_fts(&tx, &updated)?;
        tx.commit()
            .map_err(|err| MemoryError::storage(err.to_string()))?;
        Ok(updated)
    }

    pub fn record_experience_failure(
        &self,
        request: ExperienceFailure<'_>,
    ) -> Result<MemoryRecord, MemoryError> {
        let ExperienceFailure {
            title,
            error,
            tools_used,
            cause,
            attempted_solution,
            outcome,
            lesson,
            source,
        } = request;
        let content = format!(
            "Hata: {error}\nNeden: {cause}\nDenenen çözüm: {attempted_solution}\nSonuç: {outcome}\nÇıkarım: {lesson}"
        );
        let metadata = json!({
            "outcome": "failure",
            "tools_used": tools_used,
            "cause": cause,
            "attempted_solution": attempted_solution,
            "lesson": lesson,
            "verified_skill": false,
            "verified_success": false,
            "experience_status": "candidate",
            "verification_pending": true,
        });
        self.create_memory(CreateMemory {
            category: "experience",
            title,
            content: &content,
            tags: &["failure".into(), "candidate".into()],
            source,
            confidence: 0.6,
            importance: 70,
            metadata: Some(&metadata),
            memory_id: None,
            status: "active",
        })
    }

    pub fn record_experience_success(
        &self,
        title: &str,
        method: &str,
        evidence: &str,
        conditions: &str,
        source: &str,
    ) -> Result<MemoryRecord, MemoryError> {
        let content = format!("Yöntem: {method}\nKanıt: {evidence}\nKoşullar: {conditions}");
        let metadata = json!({
            "outcome": "success",
            "method": method,
            "evidence": evidence,
            "conditions": conditions,
            "verified_skill": false,
            "verified_success": false,
            "experience_status": "recorded",
        });
        self.create_memory(CreateMemory {
            category: "experience",
            title,
            content: &content,
            tags: &["success".into()],
            source,
            confidence: 0.7,
            importance: 60,
            metadata: Some(&metadata),
            memory_id: None,
            status: "active",
        })
    }

    pub fn export_memories(
        &self,
        path: &Path,
        categories: Option<&[String]>,
        allowed_root: Option<&Path>,
    ) -> Result<Value, MemoryError> {
        crate::transfer::export_memories(self, path, categories, allowed_root)
    }

    pub fn import_memories(
        &self,
        path: &Path,
        dry_run: bool,
        allowed_root: Option<&Path>,
    ) -> Result<crate::models::ImportReport, MemoryError> {
        crate::transfer::import_memories(self, path, dry_run, allowed_root)
    }

    pub fn memory_exists(&self, memory_id: &str) -> Result<bool, MemoryError> {
        memory_exists_on(&self.connection, memory_id)
    }

    pub fn insert_imported(&self, record: &MemoryRecord) -> Result<(), MemoryError> {
        insert_record(&self.connection, record)
            .map_err(|err| MemoryError::storage(err.to_string()))?;
        store_version(&self.connection, record)?;
        upsert_fts(&self.connection, record)
    }

    pub fn with_transaction<T>(
        &self,
        work: impl FnOnce(&MemoryEngine) -> Result<T, MemoryError>,
    ) -> Result<T, MemoryError> {
        let tx = self
            .connection
            .unchecked_transaction()
            .map_err(|err| MemoryError::storage(err.to_string()))?;
        match work(self) {
            Ok(value) => {
                tx.commit()
                    .map_err(|err| MemoryError::storage(err.to_string()))?;
                Ok(value)
            }
            Err(err) => Err(err),
        }
    }

    pub fn integrity_ok(&self) -> Result<bool, MemoryError> {
        integrity_ok_on(&self.connection)
    }

    pub fn journal_mode(&self) -> Result<String, MemoryError> {
        journal_mode_on(&self.connection)
    }

    pub fn foreign_keys_enabled(&self) -> Result<bool, MemoryError> {
        foreign_keys_enabled_on(&self.connection)
    }
}

fn allowed_transition(from: SkillLifecycle, to: SkillLifecycle) -> bool {
    matches!(
        (from, to),
        (SkillLifecycle::Candidate, SkillLifecycle::Testing)
            | (SkillLifecycle::Candidate, SkillLifecycle::Deprecated)
            | (SkillLifecycle::Testing, SkillLifecycle::Verified)
            | (SkillLifecycle::Testing, SkillLifecycle::Candidate)
            | (SkillLifecycle::Testing, SkillLifecycle::Deprecated)
            | (SkillLifecycle::Verified, SkillLifecycle::Active)
            | (SkillLifecycle::Verified, SkillLifecycle::Deprecated)
            | (SkillLifecycle::Active, SkillLifecycle::Deprecated)
    )
}

fn acquire_writer_lock(root: &Path) -> Result<fs::File, MemoryError> {
    let lock_path = root.join("index").join("writer.lock");
    let lock_file = fs::OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(false)
        .open(&lock_path)
        .map_err(|err| MemoryError::storage(err.to_string()))?;
    #[cfg(unix)]
    {
        use std::os::unix::io::AsRawFd;
        let rc = unsafe { libc::flock(lock_file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) };
        if rc != 0 {
            return Err(MemoryError::storage(
                "MemoryEngine yazıcı kilidi alınamadı; eşzamanlı yazma yasaktır",
            ));
        }
    }
    Ok(lock_file)
}

impl Drop for MemoryEngine {
    fn drop(&mut self) {
        #[cfg(unix)]
        {
            use std::os::unix::io::AsRawFd;
            let _ = unsafe { libc::flock(self.lock_file.as_raw_fd(), libc::LOCK_UN) };
        }
    }
}

fn ensure_layout(root: &Path) -> Result<(), MemoryError> {
    for name in [
        "user",
        "machine",
        "experience",
        "task",
        "tool",
        "skill",
        "project",
        "index",
    ] {
        fs::create_dir_all(root.join(name)).map_err(|err| MemoryError::storage(err.to_string()))?;
    }
    Ok(())
}

pub(crate) fn insert_record(
    connection: &Connection,
    record: &MemoryRecord,
) -> rusqlite::Result<usize> {
    connection.execute(
        "INSERT INTO memories (
            memory_id, category, title, content, tags_json, source, confidence,
            created_at, updated_at, last_accessed_at, access_count, importance,
            status, version, metadata_json
        ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15)",
        params![
            record.memory_id,
            record.category.as_str(),
            record.title,
            record.content,
            serde_json::to_string(&record.tags).unwrap_or_else(|_| "[]".into()),
            record.source,
            record.confidence,
            record.created_at,
            record.updated_at,
            record.last_accessed_at,
            record.access_count,
            record.importance,
            record.status.as_str(),
            record.version,
            serde_json::to_string(&record.metadata).unwrap_or_else(|_| "{}".into()),
        ],
    )
}

fn update_record(connection: &Connection, record: &MemoryRecord) -> Result<(), MemoryError> {
    connection
        .execute(
            "UPDATE memories SET
                category = ?1, title = ?2, content = ?3, tags_json = ?4, source = ?5,
                confidence = ?6, created_at = ?7, updated_at = ?8, last_accessed_at = ?9,
                access_count = ?10, importance = ?11, status = ?12, version = ?13, metadata_json = ?14
            WHERE memory_id = ?15",
            params![
                record.category.as_str(),
                record.title,
                record.content,
                serde_json::to_string(&record.tags).unwrap_or_else(|_| "[]".into()),
                record.source,
                record.confidence,
                record.created_at,
                record.updated_at,
                record.last_accessed_at,
                record.access_count,
                record.importance,
                record.status.as_str(),
                record.version,
                serde_json::to_string(&record.metadata).unwrap_or_else(|_| "{}".into()),
                record.memory_id,
            ],
        )
        .map_err(|err| MemoryError::storage(err.to_string()))?;
    Ok(())
}

pub(crate) fn store_version(
    connection: &Connection,
    record: &MemoryRecord,
) -> Result<(), MemoryError> {
    connection
        .execute(
            "INSERT OR REPLACE INTO memory_versions(memory_id, version, snapshot_json, created_at)
             VALUES (?1, ?2, ?3, ?4)",
            params![
                record.memory_id,
                record.version,
                serde_json::to_string(&record.to_dict()).unwrap_or_else(|_| "{}".into()),
                utc_now(),
            ],
        )
        .map_err(|err| MemoryError::storage(err.to_string()))?;
    Ok(())
}

pub(crate) fn upsert_fts(
    connection: &Connection,
    record: &MemoryRecord,
) -> Result<(), MemoryError> {
    connection
        .execute(
            "DELETE FROM memories_fts WHERE memory_id = ?1",
            params![record.memory_id],
        )
        .map_err(|err| MemoryError::storage(err.to_string()))?;
    if record.status == MemoryStatus::Deleted {
        return Ok(());
    }
    connection
        .execute(
            "INSERT INTO memories_fts(memory_id, category, title, content, tags) VALUES (?1, ?2, ?3, ?4, ?5)",
            params![
                record.memory_id,
                record.category.as_str(),
                record.title,
                record.content,
                record.tags.join(" "),
            ],
        )
        .map_err(|err| MemoryError::storage(err.to_string()))?;
    Ok(())
}
