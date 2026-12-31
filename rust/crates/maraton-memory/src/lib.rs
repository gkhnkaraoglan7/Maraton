//! Kalıcı bellek motoru. SQLite ana kaynaktır. Rutin işlemler onay istemez.

mod engine;
mod errors;
mod hub;
mod models;
mod query;
mod schema;
mod transfer;
mod validation;

pub use engine::MemoryEngine;
pub use errors::{
    MemoryError, MemoryNotFoundError, MemoryStorageError, MemoryTransferError,
    MemoryValidationError,
};
pub use hub::{MemoryHub, MemoryReader, DEFAULT_READER_LIMIT};
pub use models::{
    CreateMemory, ExperienceFailure, ImportReport, MemoryCategory, MemoryRecord, MemoryStatus,
    SearchHit, SearchMemory, SkillLifecycle, UpdateMemory,
};
pub use schema::SCHEMA_VERSION;
pub use transfer::{export_memories, import_memories};
