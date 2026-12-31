"""Faz 4 test yardımcıları. Dosya veya kabuk işlemi yapmaz."""

from __future__ import annotations

from datetime import timedelta

from maraton.policy.approval import Approval, InMemoryApprovalProvider, hash_arguments, utc_now
from maraton.policy.audit import InMemoryAuditSink
from maraton.policy.config_loader import load_policy_config
from maraton.policy.engine import PolicyEngine
from maraton.policy.models import RiskLevel
from maraton.tools.gateway import ToolGateway
from maraton.tools.registry import ToolRegistry

OBJECT_SCHEMA = {
    "type": "object",
    "properties": {
        "path": {"type": "string", "minLength": 1, "maxLength": 64},
        "limit": {"type": "integer", "minimum": 1, "maximum": 10},
    },
    "required": ["path"],
    "additionalProperties": False,
}

OUTPUT_SCHEMA = {
    "type": "object",
    "properties": {"ok": {"type": "boolean"}},
    "required": ["ok"],
    "additionalProperties": False,
}


def make_registry_with_tool(
    *,
    tool_id: str = "observe.status",
    risk_level: RiskLevel | str = RiskLevel.OBSERVATION,
    permissions: tuple[str, ...] = ("observe",),
    enabled: bool = True,
    input_schema: dict | None = None,
) -> ToolRegistry:
    registry = ToolRegistry()
    registry.register(
        tool_id=tool_id,
        name=tool_id,
        description="test tool",
        input_schema=input_schema or OBJECT_SCHEMA,
        output_schema=OUTPUT_SCHEMA,
        permissions=permissions,
        risk_level=risk_level,
        timeout_seconds=5,
        verification_method="none",
        idempotency_behavior="idempotent",
        enabled=enabled,
    )
    return registry


def make_gateway(
    registry: ToolRegistry,
    provider: InMemoryApprovalProvider | None = None,
) -> tuple[ToolGateway, InMemoryAuditSink, InMemoryApprovalProvider]:
    sink = InMemoryAuditSink()
    approvals = provider or InMemoryApprovalProvider()
    gateway = ToolGateway(
        registry=registry,
        policy=PolicyEngine(load_policy_config()),
        approval_provider=approvals,
        audit_sink=sink,
    )
    return gateway, sink, approvals


def issue_approval(
    provider: InMemoryApprovalProvider,
    *,
    tool_id: str,
    arguments: dict,
    approval_id: str = "appr-1",
    ttl_seconds: int = 60,
    single_use: bool = True,
    issued_delta: int = 0,
    expired: bool = False,
) -> Approval:
    now = utc_now()
    issued = now + timedelta(seconds=issued_delta)
    expires = now - timedelta(seconds=1) if expired else now + timedelta(seconds=ttl_seconds)
    approval = Approval(
        tool_id=tool_id,
        arguments_hash=hash_arguments(arguments),
        issued_at=issued,
        expires_at=expires,
        approval_id=approval_id,
        single_use=single_use,
    )
    provider.issue(approval)
    return approval
