//! Merkezi Tool Registry, güvenli çağrı kapısı ve kontrollü yürütme.

mod audit_store;
mod browser_catalog;
mod browser_policy;
mod browser_runtime;
mod cancel;
mod command_receipt;
mod discovery;
mod execution;
mod executor;
mod gateway;
mod handler;
mod models;
mod os_catalog;
mod os_ops;
mod os_scope;
mod registry;
mod schema;
mod terminal;
pub mod test_handlers;

pub use audit_store::{
    CommandReceiptBinding, ExecutionAuditError, ExecutionAuditRecord, ExecutionAuditStore,
    FailingExecutionAuditStore, ReservationAttempt, SqliteExecutionAuditStore, StoredIdempotency,
    EXECUTION_SCHEMA_VERSION,
};
pub use browser_catalog::install_browser_catalog;
pub use browser_policy::{validate_navigation_url, UrlPolicy};
pub use cancel::ExecutionCancel;
pub use command_receipt::CommandExecutionReceipt;
pub use discovery::{discover_tools_for_model, ModelToolView};
pub use execution::{ExecutionResult, ExecutionStatus, InvokeRequest};
pub use gateway::{ApprovalProviderMut, PrepareCall, ToolGateway};
pub use handler::{CancellationSupport, HandlerContext, HandlerError, ToolHandler};
pub use models::{GatewayResult, ToolDefinition, ToolDefinitionError};
pub use os_catalog::{enable_tool, install_os_catalog};
pub use os_scope::{read_file_bytes, ProjectScope};
pub use registry::{ToolNotFoundError, ToolRegistry};
pub use schema::{validate_instance, validate_schema_definition, SchemaError};
pub use terminal::{classify_termination, CommandOutcome, TerminalRuntime};
