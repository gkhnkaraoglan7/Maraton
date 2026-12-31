from __future__ import annotations

from types import SimpleNamespace

import pytest

from maraton.policy.models import RiskLevel
from maraton.tools.models import ToolDefinitionError
from maraton.tools.registry import ToolRegistry
from tests.helpers import OBJECT_SCHEMA, OUTPUT_SCHEMA, make_gateway


def _register(
    registry: ToolRegistry,
    tool_id: str,
    *,
    risk_level: RiskLevel | str = RiskLevel.OBSERVATION,
    permissions: tuple[str, ...] = ("observe",),
    enabled: bool = True,
) -> None:
    registry.register(
        tool_id=tool_id,
        name=tool_id,
        description=f"{tool_id} description",
        input_schema=OBJECT_SCHEMA,
        output_schema=OUTPUT_SCHEMA,
        permissions=permissions,
        risk_level=risk_level,
        timeout_seconds=3,
        verification_method="none",
        idempotency_behavior="idempotent",
        enabled=enabled,
    )


def _ids(views) -> set[str]:
    return {view.tool_id for view in views}


def test_enabled_permitted_observation_is_listed() -> None:
    registry = ToolRegistry()
    _register(registry, "observe.status")
    gateway, sink, _ = make_gateway(registry)
    views = gateway.list_tools_for_model(granted_permissions={"observe"})
    assert _ids(views) == {"observe.status"}
    assert views[0].name == "observe.status"
    assert views[0].description == "observe.status description"
    assert "path" in views[0].input_schema["properties"]
    assert not hasattr(views[0], "risk_level")
    assert not hasattr(views[0], "permissions")
    assert not hasattr(views[0], "enabled")
    assert sink.records == []


def test_disabled_tool_is_not_listed() -> None:
    registry = ToolRegistry()
    _register(registry, "observe.status", enabled=False)
    gateway, _, _ = make_gateway(registry)
    assert gateway.list_tools_for_model(granted_permissions={"observe"}) == ()


def test_unknown_tool_is_not_listed() -> None:
    registry = ToolRegistry()
    _register(registry, "observe.status")
    gateway, _, _ = make_gateway(registry)
    assert "missing.tool" not in _ids(
        gateway.list_tools_for_model(granted_permissions={"observe"})
    )


@pytest.mark.parametrize(
    ("tool_id", "risk", "permission"),
    [
        ("host.mouse", RiskLevel.HOST_CONTROL, "host"),
        ("sys.change", RiskLevel.SYSTEM_CHANGE, "system"),
        ("net.post", RiskLevel.EXTERNAL_EFFECT, "net"),
        ("disk.wipe", RiskLevel.DESTRUCTIVE, "disk"),
    ],
)
def test_closed_risk_tools_are_not_listed(tool_id, risk, permission) -> None:
    registry = ToolRegistry()
    _register(registry, tool_id, risk_level=risk, permissions=(permission,))
    gateway, _, _ = make_gateway(registry)
    assert gateway.list_tools_for_model(granted_permissions={permission}) == ()


def test_missing_permission_tool_is_not_listed() -> None:
    registry = ToolRegistry()
    _register(registry, "observe.status")
    gateway, _, _ = make_gateway(registry)
    assert gateway.list_tools_for_model(granted_permissions=set()) == ()


def test_invalid_risk_tool_is_not_listed() -> None:
    registry = ToolRegistry()
    with pytest.raises(ToolDefinitionError, match="risk_level"):
        _register(registry, "bad.risk", risk_level="admin")
    broken = SimpleNamespace(
        tool_id="broken.risk",
        name="broken",
        description="broken",
        input_schema=dict(OBJECT_SCHEMA),
        output_schema=dict(OUTPUT_SCHEMA),
        permissions=("observe",),
        risk_level="admin",
        timeout_seconds=1.0,
        enabled=True,
        verification_method="none",
        idempotency_behavior="idempotent",
        public_copy=lambda: broken,
    )
    registry._tools["broken.risk"] = broken
    gateway, _, _ = make_gateway(registry)
    assert gateway.list_tools_for_model(granted_permissions={"observe"}) == ()


def test_model_cannot_mutate_listed_definition() -> None:
    registry = ToolRegistry()
    _register(registry, "observe.status")
    gateway, _, _ = make_gateway(registry)
    views = gateway.list_tools_for_model(granted_permissions={"observe"})
    views[0].input_schema["properties"]["path"]["maxLength"] = 1
    stored = registry.get("observe.status")
    assert stored.input_schema["properties"]["path"]["maxLength"] == 64
    with pytest.raises(ToolDefinitionError, match="değiştiremez"):
        registry.replace_from_model(tool_id="observe.status", risk_level="observation")


def test_model_cannot_inject_fake_tool_into_list() -> None:
    registry = ToolRegistry()
    _register(registry, "observe.status")
    gateway, _, _ = make_gateway(registry)
    with pytest.raises(ToolDefinitionError, match="ekleyemez"):
        registry.add_from_model(tool_id="fake.tool")
    views = list(gateway.list_tools_for_model(granted_permissions={"observe"}))
    views.append(
        SimpleNamespace(
            tool_id="fake.tool",
            name="fake",
            description="fake",
            input_schema={},
        )
    )
    assert _ids(gateway.list_tools_for_model(granted_permissions={"observe"})) == {
        "observe.status"
    }
    assert registry.find("fake.tool") is None


def test_unlisted_tool_is_still_denied_by_gateway() -> None:
    registry = ToolRegistry()
    _register(registry, "host.mouse", risk_level=RiskLevel.HOST_CONTROL, permissions=("host",))
    gateway, _, _ = make_gateway(registry)
    assert gateway.list_tools_for_model(granted_permissions={"host"}) == ()
    result = gateway.prepare_call(
        tool_id="host.mouse",
        arguments={"path": "screen"},
        granted_permissions={"host"},
        approval_id="appr-1",
    )
    assert result.decision == "deny"
    assert result.reason == "host_control_disabled"
    assert result.execution_performed is False


def test_discovery_does_not_execute_tools() -> None:
    registry = ToolRegistry()
    _register(registry, "observe.status")
    gateway, sink, _ = make_gateway(registry)
    views = gateway.list_tools_for_model(granted_permissions={"observe"})
    assert views
    with pytest.raises(RuntimeError, match="yürütme"):
        gateway.execute("observe.status", {"path": "notes"})
    result = gateway.prepare_call(
        tool_id="observe.status",
        arguments={"path": "notes"},
        granted_permissions={"observe"},
    )
    assert result.execution_performed is False
    assert all(record.execution_performed is False for record in sink.records)


def test_listing_is_not_execution_permission() -> None:
    registry = ToolRegistry()
    _register(registry, "observe.status")
    gateway, _, _ = make_gateway(registry)
    views = gateway.list_tools_for_model(granted_permissions={"observe"})
    assert _ids(views) == {"observe.status"}
    denied = gateway.prepare_call(
        tool_id="observe.status",
        arguments={"path": "notes"},
        granted_permissions=set(),
    )
    assert denied.decision == "deny"
    assert denied.reason == "missing_permission"
    assert denied.execution_performed is False
