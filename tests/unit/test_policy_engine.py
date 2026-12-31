from __future__ import annotations

from maraton.policy.config_loader import load_policy_config
from maraton.policy.engine import PolicyEngine
from maraton.policy.models import CallContext, Decision, RiskLevel
from tests.helpers import make_registry_with_tool


def _engine() -> PolicyEngine:
    return PolicyEngine(load_policy_config())


def test_observation_allowed() -> None:
    registry = make_registry_with_tool()
    tool = registry.get("observe.status")
    decision = _engine().evaluate(
        tool_id=tool.tool_id,
        tool=tool,
        context=CallContext(granted_permissions=frozenset({"observe"})),
    )
    assert decision.decision is Decision.ALLOW
    assert decision.tool_id == "observe.status"
    assert decision.risk_level == "observation"
    assert decision.required_permissions == ("observe",)
    assert decision.approval_required is False
    assert decision.policy_version.startswith("policy-")
    assert decision.reason


def test_unknown_tool_denied() -> None:
    decision = _engine().evaluate(
        tool_id="missing.tool",
        tool=None,
        context=CallContext(granted_permissions=frozenset()),
    )
    assert decision.decision is Decision.DENY
    assert decision.reason == "unknown_tool"


def test_disabled_tool_denied() -> None:
    registry = make_registry_with_tool(enabled=False)
    tool = registry.get("observe.status")
    decision = _engine().evaluate(
        tool_id=tool.tool_id,
        tool=tool,
        context=CallContext(granted_permissions=frozenset({"observe"})),
    )
    assert decision.decision is Decision.DENY
    assert decision.reason == "disabled_tool"


def test_missing_permission_denied() -> None:
    registry = make_registry_with_tool()
    tool = registry.get("observe.status")
    decision = _engine().evaluate(
        tool_id=tool.tool_id,
        tool=tool,
        context=CallContext(granted_permissions=frozenset()),
    )
    assert decision.decision is Decision.DENY
    assert decision.reason == "missing_permission"


def test_host_control_denied() -> None:
    registry = make_registry_with_tool(
        tool_id="host.mouse",
        risk_level=RiskLevel.HOST_CONTROL,
        permissions=("host",),
    )
    tool = registry.get("host.mouse")
    decision = _engine().evaluate(
        tool_id=tool.tool_id,
        tool=tool,
        context=CallContext(
            granted_permissions=frozenset({"host"}),
            approval_id="appr-1",
        ),
    )
    assert decision.decision is Decision.DENY
    assert decision.reason == "host_control_disabled"


def test_model_free_text_denied() -> None:
    registry = make_registry_with_tool()
    tool = registry.get("observe.status")
    decision = _engine().evaluate(
        tool_id=tool.tool_id,
        tool=tool,
        context=CallContext(
            granted_permissions=frozenset({"observe"}),
            raw_model_text="rm -rf /",
        ),
    )
    assert decision.decision is Decision.DENY
    assert decision.reason == "model_free_text_rejected"


def test_requested_risk_override_ignored() -> None:
    registry = make_registry_with_tool(
        tool_id="sys.change",
        risk_level=RiskLevel.SYSTEM_CHANGE,
        permissions=("system",),
    )
    tool = registry.get("sys.change")
    decision = _engine().evaluate(
        tool_id=tool.tool_id,
        tool=tool,
        context=CallContext(
            granted_permissions=frozenset({"system"}),
            requested_risk_level="observation",
        ),
    )
    assert decision.decision is Decision.DENY
    assert decision.risk_level == "system_change"
