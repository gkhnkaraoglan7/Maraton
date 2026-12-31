"""Onay kapısı testleri. Üretim policy.toml gevşetilmez.

Bu testler yalnızca bellek içi bir PolicyConfig kopyası kullanır.
Dosyadaki host_control ve yüksek risk sınıfları kapalı kalır.
"""

from __future__ import annotations

from dataclasses import replace

from maraton.policy.approval import InMemoryApprovalProvider
from maraton.policy.audit import InMemoryAuditSink
from maraton.policy.config_loader import load_policy_config
from maraton.policy.engine import PolicyEngine
from maraton.policy.models import RiskLevel, RiskPolicy
from maraton.tools.gateway import ToolGateway
from tests.helpers import issue_approval, make_registry_with_tool


def _gateway_requiring_project_approval():
    base = load_policy_config()
    risks = dict(base.risks)
    current = risks[RiskLevel.PROJECT_CHANGE]
    risks[RiskLevel.PROJECT_CHANGE] = RiskPolicy(
        level=current.level,
        approval_required=True,
        enabled=True,
        preview_required=current.preview_required,
    )
    config = replace(base, risks=risks)
    registry = make_registry_with_tool(
        tool_id="project.write",
        risk_level=RiskLevel.PROJECT_CHANGE,
        permissions=("project",),
    )
    provider = InMemoryApprovalProvider()
    sink = InMemoryAuditSink()
    gateway = ToolGateway(
        registry=registry,
        policy=PolicyEngine(config),
        approval_provider=provider,
        audit_sink=sink,
    )
    return gateway, provider, sink


def test_approval_required_without_approval_is_not_allowed() -> None:
    gateway, _, _ = _gateway_requiring_project_approval()
    result = gateway.prepare_call(
        tool_id="project.write",
        arguments={"path": "notes"},
        granted_permissions={"project"},
    )
    assert result.execution_performed is False
    assert result.decision == "requires_approval"


def test_valid_approval_same_arguments_allows_prepare() -> None:
    gateway, provider, _ = _gateway_requiring_project_approval()
    args = {"path": "notes"}
    issue_approval(provider, tool_id="project.write", arguments=args)
    result = gateway.prepare_call(
        tool_id="project.write",
        arguments=args,
        granted_permissions={"project"},
        approval_id="appr-1",
    )
    assert result.execution_performed is False
    assert result.decision == "allow"
    assert result.approval_id == "appr-1"


def test_changed_arguments_reject_approval() -> None:
    gateway, provider, _ = _gateway_requiring_project_approval()
    issue_approval(provider, tool_id="project.write", arguments={"path": "notes"})
    result = gateway.prepare_call(
        tool_id="project.write",
        arguments={"path": "other"},
        granted_permissions={"project"},
        approval_id="appr-1",
    )
    assert result.execution_performed is False
    assert result.decision == "deny"
    assert result.reason == "approval_invalid"


def test_expired_approval_rejected_by_gateway() -> None:
    gateway, provider, _ = _gateway_requiring_project_approval()
    args = {"path": "notes"}
    issue_approval(provider, tool_id="project.write", arguments=args, expired=True)
    result = gateway.prepare_call(
        tool_id="project.write",
        arguments=args,
        granted_permissions={"project"},
        approval_id="appr-1",
    )
    assert result.execution_performed is False
    assert result.decision == "deny"
    assert result.reason == "approval_invalid"


def test_single_use_approval_rejected_on_second_gateway_call() -> None:
    gateway, provider, _ = _gateway_requiring_project_approval()
    args = {"path": "notes"}
    issue_approval(provider, tool_id="project.write", arguments=args)
    first = gateway.prepare_call(
        tool_id="project.write",
        arguments=args,
        granted_permissions={"project"},
        approval_id="appr-1",
    )
    second = gateway.prepare_call(
        tool_id="project.write",
        arguments=args,
        granted_permissions={"project"},
        approval_id="appr-1",
    )
    assert first.decision == "allow"
    assert first.execution_performed is False
    assert second.decision == "deny"
    assert second.reason == "approval_invalid"
    assert second.execution_performed is False
