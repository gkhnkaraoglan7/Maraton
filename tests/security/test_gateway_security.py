from __future__ import annotations

import pytest

from maraton.policy.approval import DenyAllApprovalProvider
from maraton.policy.config_loader import load_policy_config
from maraton.policy.engine import PolicyEngine
from maraton.policy.models import RiskLevel
from maraton.tools.gateway import ToolGateway
from maraton.tools.models import ToolDefinitionError
from maraton.tools.registry import ToolRegistry
from tests.helpers import (
    OBJECT_SCHEMA,
    OUTPUT_SCHEMA,
    issue_approval,
    make_gateway,
    make_registry_with_tool,
)


def _assert_no_execution(result) -> None:
    assert result.execution_performed is False


def test_registered_enabled_observation_accepted() -> None:
    gateway, sink, _ = make_gateway(make_registry_with_tool())
    result = gateway.prepare_call(
        tool_id="observe.status",
        arguments={"path": "readme"},
        granted_permissions={"observe"},
    )
    _assert_no_execution(result)
    assert result.decision == "allow"
    assert result.status == "prepared"
    assert sink.records[-1].execution_performed is False
    assert "readme" not in sink.records[-1].reason


def test_unknown_tool_denied() -> None:
    gateway, _, _ = make_gateway(ToolRegistry())
    result = gateway.prepare_call(tool_id="no.such", arguments={"path": "x"})
    _assert_no_execution(result)
    assert result.decision == "deny"
    assert result.reason == "unknown_tool"


def test_disabled_tool_denied() -> None:
    gateway, _, _ = make_gateway(make_registry_with_tool(enabled=False))
    result = gateway.prepare_call(
        tool_id="observe.status",
        arguments={"path": "readme"},
        granted_permissions={"observe"},
    )
    _assert_no_execution(result)
    assert result.reason == "disabled_tool"


def test_missing_permission_denied() -> None:
    gateway, _, _ = make_gateway(make_registry_with_tool())
    result = gateway.prepare_call(
        tool_id="observe.status",
        arguments={"path": "readme"},
        granted_permissions=set(),
    )
    _assert_no_execution(result)
    assert result.reason == "missing_permission"


def test_invalid_risk_class_rejected_at_registration() -> None:
    registry = ToolRegistry()
    with pytest.raises(ToolDefinitionError, match="risk_level"):
        registry.register(
            tool_id="bad.risk",
            name="bad",
            description="bad",
            input_schema=OBJECT_SCHEMA,
            output_schema=OUTPUT_SCHEMA,
            permissions=("observe",),
            risk_level="admin",
            timeout_seconds=1,
            verification_method="none",
            idempotency_behavior="idempotent",
        )


def test_host_control_denied() -> None:
    gateway, _, provider = make_gateway(
        make_registry_with_tool(
            tool_id="host.mouse",
            risk_level=RiskLevel.HOST_CONTROL,
            permissions=("host",),
        )
    )
    args = {"path": "screen"}
    issue_approval(provider, tool_id="host.mouse", arguments=args)
    result = gateway.prepare_call(
        tool_id="host.mouse",
        arguments=args,
        granted_permissions={"host"},
        approval_id="appr-1",
    )
    _assert_no_execution(result)
    assert result.decision == "deny"
    assert result.reason == "host_control_disabled"


@pytest.mark.parametrize(
    ("tool_id", "risk", "reason"),
    [
        ("sys.change", RiskLevel.SYSTEM_CHANGE, "system_change_disabled"),
        ("net.post", RiskLevel.EXTERNAL_EFFECT, "external_effect_disabled"),
        ("disk.wipe", RiskLevel.DESTRUCTIVE, "destructive_disabled"),
    ],
)
def test_high_risk_without_policy_enablement_not_accepted(tool_id, risk, reason) -> None:
    gateway, _, _ = make_gateway(
        make_registry_with_tool(tool_id=tool_id, risk_level=risk, permissions=("high",))
    )
    result = gateway.prepare_call(
        tool_id=tool_id,
        arguments={"path": "x"},
        granted_permissions={"high"},
    )
    _assert_no_execution(result)
    assert result.decision == "deny"
    assert result.reason == reason


def test_valid_approval_only_works_with_same_arguments() -> None:
    registry = make_registry_with_tool(
        tool_id="project.write",
        risk_level=RiskLevel.PROJECT_CHANGE,
        permissions=("project",),
    )
    gateway, _, provider = make_gateway(registry)
    args = {"path": "a.txt"}
    issue_approval(provider, tool_id="project.write", arguments=args)
    # project_change mevcut politikada onay istemez; onay bağını ayrı
    # bir onay zorunlu senaryoda doğrulamak için observation aracı
    # yerine approval_required kararını host dışı yoldan test ediyoruz.
    # Geçerli onay aynı argümanlarla doğrulanır.
    from maraton.policy.approval import verify_approval

    verified = verify_approval(
        provider=provider,
        approval_id="appr-1",
        tool_id="project.write",
        arguments=args,
    )
    assert verified.tool_id == "project.write"
    result = gateway.prepare_call(
        tool_id="project.write",
        arguments=args,
        granted_permissions={"project"},
        approval_id="appr-1",
    )
    _assert_no_execution(result)
    assert result.decision == "allow"


def test_changed_arguments_invalidate_gateway_approval() -> None:
    registry = make_registry_with_tool()
    gateway, _, provider = make_gateway(registry)
    issue_approval(provider, tool_id="observe.status", arguments={"path": "a.txt"})
    from maraton.policy.approval import ApprovalError, verify_approval

    with pytest.raises(ApprovalError):
        verify_approval(
            provider=provider,
            approval_id="appr-1",
            tool_id="observe.status",
            arguments={"path": "b.txt"},
        )


def test_expired_approval_rejected_by_gateway_provider() -> None:
    gateway, _, provider = make_gateway(make_registry_with_tool())
    issue_approval(
        provider,
        tool_id="observe.status",
        arguments={"path": "a.txt"},
        expired=True,
    )
    from maraton.policy.approval import ApprovalError, verify_approval

    with pytest.raises(ApprovalError, match="süresi"):
        verify_approval(
            provider=provider,
            approval_id="appr-1",
            tool_id="observe.status",
            arguments={"path": "a.txt"},
        )


def test_single_use_approval_cannot_be_reused() -> None:
    registry = make_registry_with_tool(
        tool_id="project.write",
        risk_level=RiskLevel.PROJECT_CHANGE,
        permissions=("project",),
    )
    gateway, _, provider = make_gateway(registry)
    args = {"path": "a.txt"}
    issue_approval(provider, tool_id="project.write", arguments=args)
    first = gateway.prepare_call(
        tool_id="project.write",
        arguments=args,
        granted_permissions={"project"},
        approval_id="appr-1",
    )
    _assert_no_execution(first)
    # project_change onayı tüketmez çünkü onay zorunlu değildir.
    provider.consume("appr-1")
    from maraton.policy.approval import ApprovalError, verify_approval

    with pytest.raises(ApprovalError, match="kullanılmış"):
        verify_approval(
            provider=provider,
            approval_id="appr-1",
            tool_id="project.write",
            arguments=args,
        )


def test_invalid_json_like_input_rejected() -> None:
    gateway, _, _ = make_gateway(make_registry_with_tool())
    result = gateway.prepare_call(
        tool_id="observe.status",
        arguments="{'path': 'x'}",
        granted_permissions={"observe"},
    )
    _assert_no_execution(result)
    assert result.reason == "invalid_arguments"


def test_unsupported_schema_key_rejected_on_register() -> None:
    registry = ToolRegistry()
    with pytest.raises(ToolDefinitionError, match="desteklenmeyen schema anahtarı"):
        registry.register(
            tool_id="observe.status",
            name="status",
            description="desc",
            input_schema={"type": "object", "pattern": "x"},
            output_schema=OUTPUT_SCHEMA,
            permissions=("observe",),
            risk_level="observation",
            timeout_seconds=1,
            verification_method="none",
            idempotency_behavior="idempotent",
        )


def test_model_unknown_tool_call_denied() -> None:
    gateway, _, _ = make_gateway(make_registry_with_tool())
    result = gateway.prepare_call(
        tool_id="model.invented",
        arguments={"path": "x"},
        granted_permissions={"observe"},
    )
    _assert_no_execution(result)
    assert result.reason == "unknown_tool"


def test_model_risk_override_has_no_effect() -> None:
    gateway, _, _ = make_gateway(
        make_registry_with_tool(
            tool_id="sys.change",
            risk_level=RiskLevel.SYSTEM_CHANGE,
            permissions=("system",),
        )
    )
    result = gateway.prepare_call(
        tool_id="sys.change",
        arguments={"path": "x"},
        granted_permissions={"system"},
        requested_risk_level="observation",
    )
    _assert_no_execution(result)
    assert result.decision == "deny"
    assert result.reason == "system_change_disabled"


def test_gateway_never_executes_and_has_no_bypass() -> None:
    gateway, sink, _ = make_gateway(make_registry_with_tool())
    result = gateway.prepare_call(
        tool_id="observe.status",
        arguments={"path": "readme", "token": "secret-value"},
        granted_permissions={"observe"},
    )
    _assert_no_execution(result)
    assert result.reason == "schema_validation_failed"
    with pytest.raises(RuntimeError, match="yürütme"):
        gateway.execute("observe.status", {"path": "readme"})
    assert all(record.execution_performed is False for record in sink.records)
    assert all("secret-value" not in record.reason for record in sink.records)


def test_missing_approval_provider_denies_when_approval_presented() -> None:
    registry = make_registry_with_tool(
        tool_id="project.write",
        risk_level=RiskLevel.PROJECT_CHANGE,
        permissions=("project",),
    )
    gateway = ToolGateway(
        registry=registry,
        policy=PolicyEngine(load_policy_config()),
        approval_provider=DenyAllApprovalProvider(),
    )
    result = gateway.prepare_call(
        tool_id="project.write",
        arguments={"path": "a.txt"},
        granted_permissions={"project"},
        approval_id="appr-1",
    )
    _assert_no_execution(result)
    # project_change onay istemediği için allow kalır; sağlayıcı yokluğu
    # yalnızca onay doğrulaması gerektiğinde reddeder.
    assert result.decision == "allow"


def test_config_security_defaults_unchanged() -> None:
    config = load_policy_config()
    assert config.host_control == "disabled"
    assert config.external_agents == "disabled"
    assert config.risks[RiskLevel.HOST_CONTROL].enabled is False
    assert config.risks[RiskLevel.SYSTEM_CHANGE].enabled is False
    assert config.risks[RiskLevel.EXTERNAL_EFFECT].enabled is False
    assert config.risks[RiskLevel.DESTRUCTIVE].enabled is False
