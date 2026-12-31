use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashSet;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MemoryCategory {
    User,
    Machine,
    Experience,
    Task,
    Tool,
    Skill,
    Project,
}

impl MemoryCategory {
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "user" => Some(Self::User),
            "machine" => Some(Self::Machine),
            "experience" => Some(Self::Experience),
            "task" => Some(Self::Task),
            "tool" => Some(Self::Tool),
            "skill" => Some(Self::Skill),
            "project" => Some(Self::Project),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::User => "user",
            Self::Machine => "machine",
            Self::Experience => "experience",
            Self::Task => "task",
            Self::Tool => "tool",
            Self::Skill => "skill",
            Self::Project => "project",
        }
    }

    pub fn all() -> [Self; 7] {
        [
            Self::User,
            Self::Machine,
            Self::Experience,
            Self::Task,
            Self::Tool,
            Self::Skill,
            Self::Project,
        ]
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MemoryStatus {
    Active,
    Archived,
    Deleted,
}

impl MemoryStatus {
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "active" => Some(Self::Active),
            "archived" => Some(Self::Archived),
            "deleted" => Some(Self::Deleted),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Active => "active",
            Self::Archived => "archived",
            Self::Deleted => "deleted",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SkillLifecycle {
    Candidate,
    Testing,
    Verified,
    Active,
    Deprecated,
}

impl SkillLifecycle {
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "candidate" => Some(Self::Candidate),
            "testing" => Some(Self::Testing),
            "verified" => Some(Self::Verified),
            "active" => Some(Self::Active),
            "deprecated" => Some(Self::Deprecated),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Candidate => "candidate",
            Self::Testing => "testing",
            Self::Verified => "verified",
            Self::Active => "active",
            Self::Deprecated => "deprecated",
        }
    }
}

pub const EXPORT_SCHEMA_VERSION: &str = "maraton-memory-export-v1";
pub const IMPORTANCE_MIN: i64 = 0;
pub const IMPORTANCE_MAX: i64 = 100;

pub fn portable_categories() -> HashSet<MemoryCategory> {
    HashSet::from([
        MemoryCategory::User,
        MemoryCategory::Experience,
        MemoryCategory::Task,
        MemoryCategory::Tool,
        MemoryCategory::Skill,
        MemoryCategory::Project,
    ])
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MemoryRecord {
    pub memory_id: String,
    pub category: MemoryCategory,
    pub title: String,
    pub content: String,
    pub tags: Vec<String>,
    pub source: String,
    pub confidence: f64,
    pub created_at: String,
    pub updated_at: String,
    pub last_accessed_at: String,
    pub access_count: i64,
    pub importance: i64,
    pub status: MemoryStatus,
    pub version: i64,
    pub metadata: Value,
}

impl MemoryRecord {
    pub fn to_dict(&self) -> Value {
        serde_json::json!({
            "memory_id": self.memory_id,
            "category": self.category.as_str(),
            "title": self.title,
            "content": self.content,
            "tags": self.tags,
            "source": self.source,
            "confidence": self.confidence,
            "created_at": self.created_at,
            "updated_at": self.updated_at,
            "last_accessed_at": self.last_accessed_at,
            "access_count": self.access_count,
            "importance": self.importance,
            "status": self.status.as_str(),
            "version": self.version,
            "metadata": self.metadata,
        })
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct SearchHit {
    pub memory_id: String,
    pub category: String,
    pub title: String,
    pub summary: String,
    pub tags: Vec<String>,
    pub status: String,
    pub importance: i64,
    pub confidence: f64,
    pub updated_at: String,
    pub last_accessed_at: String,
    pub match_text: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportReport {
    pub dry_run: bool,
    pub imported: Vec<String>,
    pub conflicts: Vec<String>,
    pub rejected: Vec<String>,
    pub message: String,
}
