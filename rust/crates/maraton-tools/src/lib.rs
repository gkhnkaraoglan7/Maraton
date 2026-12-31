//! Merkezi Tool Registry, güvenli çağrı kapısı ve kontrollü yürütme.

mod audit_store;
mod cancel;
mod discovery;
mod execution;
mod executor;
mod gateway;
mod handler;
mod models;
mod registry;
mod schema;
pub mod test_handlers;

pub use audit_store::{
    ExecutionAuditError, ExecutionAuditRecord, ExecutionAuditStore, FailingExecutionAuditStore,
    ReservationAttempt, SqliteExecutionAuditStore, StoredIdempotency, EXECUTION_SCHEMA_VERSION,
};
pub use cancel::ExecutionCancel;
pub use discovery::{discover_tools_for_model, ModelToolView};
pub use execution::{ExecutionResult, ExecutionStatus, InvokeRequest};
pub use gateway::{ApprovalProviderMut, ToolGateway};
pub use handler::{CancellationSupport, HandlerContext, HandlerError, ToolHandler};
pub use models::{GatewayResult, ToolDefinition, ToolDefinitionError};
pub use registry::{ToolNotFoundError, ToolRegistry};
pub use schema::{validate_instance, validate_schema_definition, SchemaError};
