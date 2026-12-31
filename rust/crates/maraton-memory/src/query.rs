use crate::errors::MemoryError;
use crate::models::{MemoryCategory, MemoryRecord, MemoryStatus, SearchHit, SearchMemory};
use crate::schema::check_integrity;
use crate::validation::{
    fts_query, require_category, require_memory_id, require_status, require_tags,
};
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Value};
use std::collections::HashSet;

const SORT_COLUMNS: [(&str, &str); 4] = [
    ("importance", "importance DESC"),
    ("confidence", "confidence DESC"),
    ("last_accessed_at", "last_accessed_at DESC"),
    ("updated_at", "updated_at DESC"),
];

pub(crate) fn search_memory_on(
    connection: &Connection,
    request: SearchMemory<'_>,
) -> Result<Vec<SearchHit>, MemoryError> {
    let SearchMemory {
        query,
        category,
        tags,
        status,
        sort_by,
        limit,
        offset,
    } = request;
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
    let mut stmt = connection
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

pub(crate) fn get_memory_readonly(
    connection: &Connection,
    memory_id: &str,
    include_deleted: bool,
) -> Result<MemoryRecord, MemoryError> {
    let record_id = require_memory_id(memory_id)?;
    let record = load_record(connection, &record_id)?;
    if record.status == MemoryStatus::Deleted && !include_deleted {
        return Err(MemoryError::not_found(record_id));
    }
    Ok(record)
}

pub(crate) fn list_memories_on(
    connection: &Connection,
    category: Option<&str>,
    status: Option<&str>,
    limit: i64,
    offset: i64,
) -> Result<Vec<MemoryRecord>, MemoryError> {
    let hits = search_memory_on(
        connection,
        SearchMemory {
            query: None,
            category,
            tags: None,
            status,
            sort_by: "updated_at",
            limit: limit.min(100),
            offset,
        },
    )?;
    let mut records = Vec::new();
    for hit in hits {
        records.push(get_memory_readonly(connection, &hit.memory_id, true)?);
    }
    Ok(records)
}

pub(crate) fn get_memory_history_on(
    connection: &Connection,
    memory_id: &str,
) -> Result<Vec<MemoryRecord>, MemoryError> {
    let record_id = require_memory_id(memory_id)?;
    load_record(connection, &record_id)?;
    let mut stmt = connection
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
    let current = load_record(connection, &record_id)?;
    if history.last().map(|item| item.version) != Some(current.version) {
        history.push(current);
    }
    Ok(history)
}

pub(crate) fn memory_exists_on(
    connection: &Connection,
    memory_id: &str,
) -> Result<bool, MemoryError> {
    let found: Option<String> = connection
        .query_row(
            "SELECT memory_id FROM memories WHERE memory_id = ?1",
            params![memory_id],
            |row| row.get(0),
        )
        .optional()
        .map_err(|err| MemoryError::storage(err.to_string()))?;
    Ok(found.is_some())
}

pub(crate) fn integrity_ok_on(connection: &Connection) -> Result<bool, MemoryError> {
    check_integrity(connection)?;
    Ok(true)
}

pub(crate) fn journal_mode_on(connection: &Connection) -> Result<String, MemoryError> {
    connection
        .query_row("PRAGMA journal_mode", [], |row| row.get(0))
        .map_err(|err| MemoryError::storage(err.to_string()))
}

pub(crate) fn foreign_keys_enabled_on(connection: &Connection) -> Result<bool, MemoryError> {
    let value: i64 = connection
        .query_row("PRAGMA foreign_keys", [], |row| row.get(0))
        .map_err(|err| MemoryError::storage(err.to_string()))?;
    Ok(value == 1)
}

pub(crate) fn load_record(
    connection: &Connection,
    memory_id: &str,
) -> Result<MemoryRecord, MemoryError> {
    connection
        .query_row(
            "SELECT * FROM memories WHERE memory_id = ?1",
            params![memory_id],
            row_to_record,
        )
        .optional()
        .map_err(|err| MemoryError::storage(err.to_string()))?
        .ok_or_else(|| MemoryError::not_found(memory_id))
}

pub(crate) fn row_to_record(row: &rusqlite::Row<'_>) -> rusqlite::Result<MemoryRecord> {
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

pub(crate) fn snapshot_to_record(payload: &Value) -> Result<MemoryRecord, MemoryError> {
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
