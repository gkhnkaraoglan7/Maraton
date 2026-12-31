//! Kalıcı bellek motoru. SQLite ana kaynaktır. Rutin işlemler onay istemez.

mod engine;
mod errors;
mod models;
mod schema;
mod transfer;
mod validation;

pub use engine::MemoryEngine;
pub use errors::{
    MemoryError, MemoryNotFoundError, MemoryStorageError, MemoryTransferError,
    MemoryValidationError,
};
pub use models::{
    ImportReport, MemoryCategory, MemoryRecord, MemoryStatus, SearchHit, SkillLifecycle,
};
pub use schema::SCHEMA_VERSION;
pub use transfer::{export_memories, import_memories};
