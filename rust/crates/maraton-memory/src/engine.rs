use crate::errors::MemoryError;
use crate::models::{MemoryCategory, MemoryRecord, MemoryStatus, SearchHit, SkillLifecycle};
use crate::schema::{apply_migrations, check_integrity};
use crate::validation::{
    fts_query, reject_confirmed_secrets, require_category, require_confidence, require_importance,
    require_memory_id, require_metadata, require_skill_lifecycle, require_status, require_tags,
    require_text, utc_now, MAX_CONTENT, MAX_TITLE,
};
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Value};
use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use uuid::Uuid;

const SORT_COLUMNS: [(&str, &str); 4] = [
    ("importance", "importance DESC"),
    ("confidence", "confidence DESC"),
    ("last_accessed_at", "last_accessed_at DESC"),
    ("updated_at", "updated_at DESC"),
];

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
        apply_migrations(&connection)?;
        Ok(Self {
            root,
            db_path,
            connection,
            lock_file,
        })
    }

    pub fn create_memory(
        &self,
        category: &str,
        title: &str,
        content: &str,
        tags: &[String],
        source: &str,
        confidence: f64,
        importance: i64,
        metadata: Option<&Value>,
        memory_id: Option<&str>,
        status: &str,
    ) -> Result<MemoryRecord, MemoryError> {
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
        let record_id = require_memory_id(memory_id)?;
        let mut record = self.load(&record_id)?;
        if record.status == MemoryStatus::Deleted && !include_deleted {
            return Err(MemoryError::not_found(record_id));
        }
        if touch {
            let now = utc_now();
            self.connection
                .execute(
                    "UPDATE memories SET last_accessed_at = ?1, access_count = access_count + 1 WHERE memory_id = ?2",
                    params![now, record_id],
                )
                .map_err(|err| MemoryError::storage(err.to_string()))?;
            record = self.load(&record_id)?;
        }
        Ok(record)
    }

    pub fn update_memory(
        &self,
        memory_id: &str,
        title: Option<&str>,
        content: Option<&str>,
        tags: Option<&[String]>,
        source: Option<&str>,
        confidence: Option<f64>,
        importance: Option<i64>,
        metadata: Option<&Value>,
        status: Option<&str>,
    ) -> Result<MemoryRecord, MemoryError> {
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
        self.update_memory(
            memory_id,
            None,
            None,
            None,
            None,
            None,
            None,
            None,
            Some("archived"),
        )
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
        let Some((_, order)) = SORT_COLUMNS.iter().find(|(name, _)| *name == sort_by) else {
            return Err(MemoryError::validation("geçersiz sıralama"));
        };
        if !(1..=100).contains(&limit) {
            return Err(MemoryError::validation("geçersiz limit"));
        }
        if offset < 0 {
            return Err(MemoryError::validation("geçersiz offset"));
        }
        let mut clauses = vec!["1 = 1".to_string()];
        let mut params_vec: Vec<Box<dyn rusqlite::types::ToSql>> = Vec::new();
        if let Some(category) = category {
            clauses.push("m.category = ?".into());
            params_vec.push(Box::new(require_category(category)?.as_str().to_string()));
        }
        if let Some(status) = status {
            clauses.push("m.status = ?".into());
            params_vec.push(Box::new(require_status(status)?.as_str().to_string()));
        }
        let mut match_text = String::new();
        let mut join = String::new();
        if let Some(query) = query.filter(|value| !value.is_empty()) {
            let Some(matched) = fts_query(query) else {
                return Ok(Vec::new());
            };
            clauses.push("memories_fts MATCH ?".into());
            params_vec.push(Box::new(matched));
            match_text = query.to_string();
            join = "JOIN memories_fts ON memories_fts.memory_id = m.memory_id".into();
        }
        let sql = format!(
            "SELECT m.* FROM memories AS m {join} WHERE {} ORDER BY m.{order} LIMIT ? OFFSET ?",
            clauses.join(" AND ")
        );
        params_vec.push(Box::new(limit));
        params_vec.push(Box::new(offset));
        let param_refs: Vec<&dyn rusqlite::types::ToSql> =
            params_vec.iter().map(|item| item.as_ref()).collect();
        let mut stmt = self
            .connection
            .prepare(&sql)
            .map_err(|err| MemoryError::storage(err.to_string()))?;
        let rows = stmt
            .query_map(param_refs.as_slice(), row_to_record)
            .map_err(|err| MemoryError::storage(err.to_string()))?;
        let wanted: HashSet<String> = match tags {
            Some(values) => require_tags(values)?.into_iter().collect(),
            None => HashSet::new(),
        };
        let mut hits = Vec::new();
        for row in rows {
            let record = row.map_err(|err| MemoryError::storage(err.to_string()))?;
            if !wanted.is_empty() && !wanted.is_subset(&record.tags.iter().cloned().collect()) {
                continue;
            }
            let summary: String = record.content.chars().take(240).collect();
            hits.push(SearchHit {
                memory_id: record.memory_id,
                category: record.category.as_str().into(),
                title: record.title,
                summary,
                tags: record.tags,
                status: record.status.as_str().into(),
                importance: record.importance,
                confidence: record.confidence,
                updated_at: record.updated_at,
                last_accessed_at: record.last_accessed_at,
                match_text: match_text.clone(),
            });
        }
        Ok(hits)
    }

    pub fn list_memories(
        &self,
        category: Option<&str>,
        status: Option<&str>,
        limit: i64,
        offset: i64,
    ) -> Result<Vec<MemoryRecord>, MemoryError> {
        let hits = self.search_memory(
            None,
            category,
            None,
            status,
            "updated_at",
            limit.min(100),
            offset,
        )?;
        let mut records = Vec::new();
        for hit in hits {
            records.push(self.get_memory(&hit.memory_id, true, false)?);
        }
        Ok(records)
    }

    pub fn get_memory_history(&self, memory_id: &str) -> Result<Vec<MemoryRecord>, MemoryError> {
        let record_id = require_memory_id(memory_id)?;
        self.load(&record_id)?;
        let mut stmt = self
            .connection
            .prepare(
                "SELECT snapshot_json FROM memory_versions WHERE memory_id = ?1 ORDER BY version ASC",
            )
            .map_err(|err| MemoryError::storage(err.to_string()))?;
        let rows = stmt
            .query_map(params![record_id], |row| row.get::<_, String>(0))
            .map_err(|err| MemoryError::storage(err.to_string()))?;
        let mut history = Vec::new();
        for row in rows {
            let payload: Value =
                serde_json::from_str(&row.map_err(|err| MemoryError::storage(err.to_string()))?)
                    .map_err(|err| MemoryError::storage(err.to_string()))?;
            history.push(snapshot_to_record(&payload)?);
        }
        let current = self.load(&record_id)?;
        if history.last().map(|item| item.version) != Some(current.version) {
            history.push(current);
        }
        Ok(history)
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
        title: &str,
        error: &str,
        tools_used: &[String],
        cause: &str,
        attempted_solution: &str,
        outcome: &str,
        lesson: &str,
        source: &str,
    ) -> Result<MemoryRecord, MemoryError> {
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
        });
        self.create_memory(
            "experience",
            title,
            &content,
            &["failure".into()],
            source,
            0.6,
            70,
            Some(&metadata),
            None,
            "active",
        )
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
        });
        self.create_memory(
            "experience",
            title,
            &content,
            &["success".into()],
            source,
            0.7,
            60,
            Some(&metadata),
            None,
            "active",
        )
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
        let found: Option<String> = self
            .connection
            .query_row(
                "SELECT memory_id FROM memories WHERE memory_id = ?1",
                params![memory_id],
                |row| row.get(0),
            )
            .optional()
            .map_err(|err| MemoryError::storage(err.to_string()))?;
        Ok(found.is_some())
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
        check_integrity(&self.connection)?;
        Ok(true)
    }

    pub fn journal_mode(&self) -> Result<String, MemoryError> {
        self.connection
            .query_row("PRAGMA journal_mode", [], |row| row.get(0))
            .map_err(|err| MemoryError::storage(err.to_string()))
    }

    pub fn foreign_keys_enabled(&self) -> Result<bool, MemoryError> {
        let value: i64 = self
            .connection
            .query_row("PRAGMA foreign_keys", [], |row| row.get(0))
            .map_err(|err| MemoryError::storage(err.to_string()))?;
        Ok(value == 1)
    }

    fn load(&self, memory_id: &str) -> Result<MemoryRecord, MemoryError> {
        self.connection
            .query_row(
                "SELECT * FROM memories WHERE memory_id = ?1",
                params![memory_id],
                row_to_record,
            )
            .optional()
            .map_err(|err| MemoryError::storage(err.to_string()))?
            .ok_or_else(|| MemoryError::not_found(memory_id))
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

fn row_to_record(row: &rusqlite::Row<'_>) -> rusqlite::Result<MemoryRecord> {
    let category: String = row.get("category")?;
    let status: String = row.get("status")?;
    let tags_json: String = row.get("tags_json")?;
    let metadata_json: String = row.get("metadata_json")?;
    Ok(MemoryRecord {
        memory_id: row.get("memory_id")?,
        category: MemoryCategory::parse(&category).unwrap_or(MemoryCategory::User),
        title: row.get("title")?,
        content: row.get("content")?,
        tags: serde_json::from_str(&tags_json).unwrap_or_default(),
        source: row.get("source")?,
        confidence: row.get("confidence")?,
        created_at: row.get("created_at")?,
        updated_at: row.get("updated_at")?,
        last_accessed_at: row.get("last_accessed_at")?,
        access_count: row.get("access_count")?,
        importance: row.get("importance")?,
        status: MemoryStatus::parse(&status).unwrap_or(MemoryStatus::Active),
        version: row.get("version")?,
        metadata: serde_json::from_str(&metadata_json).unwrap_or(json!({})),
    })
}

fn snapshot_to_record(payload: &Value) -> Result<MemoryRecord, MemoryError> {
    Ok(MemoryRecord {
        memory_id: payload["memory_id"].as_str().unwrap_or_default().into(),
        category: require_category(payload["category"].as_str().unwrap_or(""))?,
        title: payload["title"].as_str().unwrap_or_default().into(),
        content: payload["content"].as_str().unwrap_or_default().into(),
        tags: payload["tags"]
            .as_array()
            .map(|items| {
                items
                    .iter()
                    .filter_map(|item| item.as_str().map(ToString::to_string))
                    .collect()
            })
            .unwrap_or_default(),
        source: payload["source"].as_str().unwrap_or_default().into(),
        confidence: payload["confidence"].as_f64().unwrap_or(0.0),
        created_at: payload["created_at"].as_str().unwrap_or_default().into(),
        updated_at: payload["updated_at"].as_str().unwrap_or_default().into(),
        last_accessed_at: payload["last_accessed_at"]
            .as_str()
            .unwrap_or_default()
            .into(),
        access_count: payload["access_count"].as_i64().unwrap_or(0),
        importance: payload["importance"].as_i64().unwrap_or(0),
        status: require_status(payload["status"].as_str().unwrap_or(""))?,
        version: payload["version"].as_i64().unwrap_or(1),
        metadata: payload
            .get("metadata")
            .cloned()
            .unwrap_or_else(|| json!({})),
    })
}
