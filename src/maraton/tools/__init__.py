"""Merkezi Tool Registry ve güvenli çağrı kapısı."""

from maraton.tools.discovery import ModelToolView, discover_tools_for_model
from maraton.tools.gateway import ToolGateway
from maraton.tools.models import GatewayResult, ToolDefinition, ToolDefinitionError
from maraton.tools.registry import ToolNotFoundError, ToolRegistry
from maraton.tools.schema_validator import (
    SchemaError,
    validate_instance,
    validate_schema_definition,
)

__all__ = [
    "GatewayResult",
    "ModelToolView",
    "SchemaError",
    "ToolDefinition",
    "ToolDefinitionError",
    "ToolGateway",
    "ToolNotFoundError",
    "ToolRegistry",
    "discover_tools_for_model",
    "validate_instance",
    "validate_schema_definition",
]
