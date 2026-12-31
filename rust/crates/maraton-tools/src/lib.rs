//! Merkezi Tool Registry ve güvenli çağrı kapısı. Yürütme yoktur.

mod discovery;
mod gateway;
mod models;
mod registry;
mod schema;

pub use discovery::{discover_tools_for_model, ModelToolView};
pub use gateway::{ApprovalProviderMut, ToolGateway};
pub use models::{GatewayResult, ToolDefinition, ToolDefinitionError};
pub use registry::{ToolNotFoundError, ToolRegistry};
pub use schema::{validate_instance, validate_schema_definition, SchemaError};
