"""Merkezi Policy Engine. Bilinmeyen değerleri reddeder."""

from __future__ import annotations

from typing import Protocol

from maraton.policy.models import (
    CallContext,
    Decision,
    PolicyConfig,
    PolicyDecision,
    RiskLevel,
)


class ToolView(Protocol):
    tool_id: str
    enabled: bool
    risk_level: RiskLevel
    permissions: tuple[str, ...]


class PolicyEngine:
    def __init__(self, config: PolicyConfig) -> None:
        self._config = config

    @property
    def version(self) -> str:
        return self._config.version

    def evaluate(
        self,
        *,
        tool_id: str,
        tool: ToolView | None,
        context: CallContext,
    ) -> PolicyDecision:
        if context.raw_model_text:
            return self._deny(
                tool_id=tool_id,
                reason="model_free_text_rejected",
                risk_level="",
                permissions=(),
                approval_required=False,
            )

        if tool is None:
            return self._deny(
                tool_id=tool_id,
                reason="unknown_tool",
                risk_level="",
                permissions=(),
                approval_required=False,
            )

        if tool.tool_id != tool_id:
            return self._deny(
                tool_id=tool_id,
                reason="tool_identity_mismatch",
                risk_level="",
                permissions=(),
                approval_required=False,
            )

        if not tool.enabled:
            return self._deny(
                tool_id=tool.tool_id,
                reason="disabled_tool",
                risk_level=tool.risk_level.value,
                permissions=tool.permissions,
                approval_required=False,
            )

        risk = RiskLevel.parse(tool.risk_level)
        if risk is None:
            return self._deny(
                tool_id=tool.tool_id,
                reason="invalid_risk_level",
                risk_level=str(tool.risk_level),
                permissions=tool.permissions,
                approval_required=False,
            )

        missing = tuple(
            permission
            for permission in tool.permissions
            if permission not in context.granted_permissions
        )
        if missing:
            return self._deny(
                tool_id=tool.tool_id,
                reason="missing_permission",
                risk_level=risk.value,
                permissions=tool.permissions,
                approval_required=False,
            )

        risk_policy = self._config.risks.get(risk)
        if risk_policy is None:
            return self._deny(
                tool_id=tool.tool_id,
                reason="invalid_risk_level",
                risk_level=risk.value,
                permissions=tool.permissions,
                approval_required=False,
            )

        if risk is RiskLevel.HOST_CONTROL:
            return self._deny(
                tool_id=tool.tool_id,
                reason="host_control_disabled",
                risk_level=risk.value,
                permissions=tool.permissions,
                approval_required=True,
            )

        if not risk_policy.enabled:
            return self._deny(
                tool_id=tool.tool_id,
                reason=f"{risk.value}_disabled",
                risk_level=risk.value,
                permissions=tool.permissions,
                approval_required=risk_policy.approval_required,
            )

        if context.policy_scope is not None and risk not in context.policy_scope:
            return self._deny(
                tool_id=tool.tool_id,
                reason="outside_policy_scope",
                risk_level=risk.value,
                permissions=tool.permissions,
                approval_required=risk_policy.approval_required,
            )

        if risk_policy.approval_required and not context.approval_id:
            return PolicyDecision(
                decision=Decision.REQUIRES_APPROVAL,
                reason="approval_required",
                tool_id=tool.tool_id,
                risk_level=risk.value,
                required_permissions=tool.permissions,
                approval_required=True,
                policy_version=self._config.version,
            )

        return PolicyDecision(
            decision=Decision.ALLOW,
            reason="allowed",
            tool_id=tool.tool_id,
            risk_level=risk.value,
            required_permissions=tool.permissions,
            approval_required=risk_policy.approval_required,
            policy_version=self._config.version,
        )

    def _deny(
        self,
        *,
        tool_id: str,
        reason: str,
        risk_level: str,
        permissions: tuple[str, ...],
        approval_required: bool,
    ) -> PolicyDecision:
        return PolicyDecision(
            decision=Decision.DENY,
            reason=reason,
            tool_id=tool_id,
            risk_level=risk_level,
            required_permissions=permissions,
            approval_required=approval_required,
            policy_version=self._config.version,
        )
