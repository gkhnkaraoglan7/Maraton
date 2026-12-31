from __future__ import annotations

import pytest

from maraton.policy.models import RiskLevel
from maraton.tools.models import ToolDefinitionError
from maraton.tools.registry import ToolNotFoundError, ToolRegistry
from tests.helpers import OBJECT_SCHEMA, OUTPUT_SCHEMA


def _register(registry: ToolRegistry, tool_id: str, enabled: bool = False) -> None:
    registry.register(
        tool_id=tool_id,
        name=tool_id,
        description="desc",
        input_schema=OBJECT_SCHEMA,
        output_schema=OUTPUT_SCHEMA,
        permissions=("observe",),
        risk_level=RiskLevel.OBSERVATION,
        timeout_seconds=3,
        verification_method="none",
        idempotency_behavior="idempotent",
        enabled=enabled,
    )


def test_duplicate_tool_id_rejected() -> None:
    registry = ToolRegistry()
    _register(registry, "observe.status")
    with pytest.raises(ToolDefinitionError, match="zaten kayıtlı"):
        _register(registry, "observe.status")


def test_new_tool_disabled_by_default() -> None:
    registry = ToolRegistry()
    tool = registry.register(
        tool_id="observe.status",
        name="status",
        description="desc",
        input_schema=OBJECT_SCHEMA,
        output_schema=OUTPUT_SCHEMA,
        permissions=("observe",),
        risk_level="observation",
        timeout_seconds=3,
        verification_method="none",
        idempotency_behavior="conditional",
    )
    assert tool.enabled is False
    assert registry.list_enabled_for_model() == ()


def test_unknown_lookup_raises() -> None:
    registry = ToolRegistry()
    with pytest.raises(ToolNotFoundError):
        registry.get("missing.tool")


def test_returned_definition_is_copy() -> None:
    registry = ToolRegistry()
    _register(registry, "observe.status", enabled=True)
    first = registry.get("observe.status")
    first.input_schema["properties"]["path"]["maxLength"] = 1
    second = registry.get("observe.status")
    assert second.input_schema["properties"]["path"]["maxLength"] == 64


def test_model_cannot_replace_definition() -> None:
    registry = ToolRegistry()
    with pytest.raises(ToolDefinitionError, match="değiştiremez"):
        registry.replace_from_model(tool_id="observe.status", risk_level="observation")


def test_invalid_idempotency_rejected() -> None:
    registry = ToolRegistry()
    with pytest.raises(ToolDefinitionError, match="idempotency"):
        registry.register(
            tool_id="observe.status",
            name="status",
            description="desc",
            input_schema=OBJECT_SCHEMA,
            output_schema=OUTPUT_SCHEMA,
            permissions=("observe",),
            risk_level="observation",
            timeout_seconds=3,
            verification_method="none",
            idempotency_behavior="sometimes",
        )
