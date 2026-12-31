"""Tek güvenlik kapısı. Bu fazda hiçbir araç fonksiyonu çalıştırılmaz."""

from __future__ import annotations

from typing import Any, Mapping

from maraton.policy.approval import (
    ApprovalError,
    ApprovalProvider,
    DenyAllApprovalProvider,
    verify_approval,
)
from maraton.policy.audit import AuditSink, InMemoryAuditSink, build_audit_record
from maraton.policy.engine import PolicyEngine
from maraton.policy.models import CallContext, Decision, RiskLevel
from maraton.tools.discovery import ModelToolView, discover_tools_for_model
from maraton.tools.models import GatewayResult
from maraton.tools.registry import ToolRegistry
from maraton.tools.schema_validator import SchemaError, validate_instance


class ToolGateway:
    def __init__(
        self,
        *,
        registry: ToolRegistry,
        policy: PolicyEngine,
        approval_provider: ApprovalProvider | None = None,
        audit_sink: AuditSink | None = None,
    ) -> None:
        self._registry = registry
        self._policy = policy
        self._approval_provider = approval_provider or DenyAllApprovalProvider()
        self._audit = audit_sink or InMemoryAuditSink()

    @property
    def audit_sink(self) -> AuditSink:
        return self._audit

    def prepare_call(
        self,
        *,
        tool_id: str,
        arguments: object,
        granted_permissions: frozenset[str] | set[str] | tuple[str, ...] = (),
        approval_id: str | None = None,
        requested_risk_level: object = None,
        raw_model_text: str | None = None,
        policy_scope: frozenset | None = None,
    ) -> GatewayResult:
        context = CallContext(
            granted_permissions=frozenset(granted_permissions),
            approval_id=approval_id,
            requested_risk_level=requested_risk_level,
            raw_model_text=raw_model_text,
            policy_scope=policy_scope,
        )
        result = self._decide(tool_id=tool_id, arguments=arguments, context=context)
        if result.execution_performed:
            raise RuntimeError("gateway yürütme yapamaz")
        self._audit.write(
            build_audit_record(
                tool_id=result.tool_id,
                decision=result.decision,
                risk_level=self._risk_for_audit(tool_id),
                reason=result.reason,
                approval_required=result.decision == Decision.REQUIRES_APPROVAL.value
                or result.reason.endswith("_disabled")
                or result.reason == "host_control_disabled",
                execution_performed=False,
            )
        )
        return result

    def list_tools_for_model(
        self,
        *,
        granted_permissions: frozenset[str] | set[str] | tuple[str, ...] = (),
        policy_scope: frozenset[RiskLevel] | None = None,
    ) -> tuple[ModelToolView, ...]:
        """Model kataloğu. Aynı Policy Engine kullanılır. Yürütme yapılmaz."""
        return discover_tools_for_model(
            registry=self._registry,
            policy=self._policy,
            granted_permissions=granted_permissions,
            policy_scope=policy_scope,
        )

    def execute(self, *_args: object, **_kwargs: object) -> None:
        raise RuntimeError("bu fazda araç yürütme yolu yoktur")

    def _decide(
        self,
        *,
        tool_id: str,
        arguments: object,
        context: CallContext,
    ) -> GatewayResult:
        tool = self._registry.find(tool_id)
        if tool is None:
            decision = self._policy.evaluate(
                tool_id=tool_id, tool=None, context=context
            )
            return self._result(decision, validated=None, approval_id=None)

        if not tool.enabled:
            decision = self._policy.evaluate(
                tool_id=tool_id, tool=tool, context=context
            )
            return self._result(decision, validated=None, approval_id=None)

        if not isinstance(arguments, Mapping) or isinstance(arguments, (str, bytes)):
            return GatewayResult(
                status="denied",
                tool_id=tool_id,
                decision=Decision.DENY.value,
                reason="invalid_arguments",
                validated_arguments=None,
                approval_id=None,
                execution_performed=False,
            )

        try:
            validate_instance(dict(arguments), tool.input_schema)
        except SchemaError:
            return GatewayResult(
                status="denied",
                tool_id=tool_id,
                decision=Decision.DENY.value,
                reason="schema_validation_failed",
                validated_arguments=None,
                approval_id=None,
                execution_performed=False,
            )

        validated = dict(arguments)
        decision = self._policy.evaluate(tool_id=tool_id, tool=tool, context=context)

        if decision.decision is Decision.DENY:
            return self._result(decision, validated=validated, approval_id=None)

        if decision.decision is Decision.REQUIRES_APPROVAL or (
            decision.approval_required and context.approval_id
        ):
            if not context.approval_id:
                return self._result(decision, validated=validated, approval_id=None)
            try:
                approval = verify_approval(
                    provider=self._approval_provider,
                    approval_id=context.approval_id,
                    tool_id=tool_id,
                    arguments=validated,
                )
            except ApprovalError:
                return GatewayResult(
                    status="denied",
                    tool_id=tool_id,
                    decision=Decision.DENY.value,
                    reason="approval_invalid",
                    validated_arguments=validated,
                    approval_id=context.approval_id,
                    execution_performed=False,
                )
            if approval.single_use:
                self._approval_provider.consume(approval.approval_id)
            return GatewayResult(
                status="prepared",
                tool_id=tool_id,
                decision=Decision.ALLOW.value,
                reason="allowed_with_approval",
                validated_arguments=validated,
                approval_id=approval.approval_id,
                execution_performed=False,
            )

        if decision.decision is Decision.ALLOW:
            return GatewayResult(
                status="prepared",
                tool_id=tool_id,
                decision=Decision.ALLOW.value,
                reason=decision.reason,
                validated_arguments=validated,
                approval_id=None,
                execution_performed=False,
            )

        return GatewayResult(
            status="denied",
            tool_id=tool_id,
            decision=Decision.DENY.value,
            reason="unknown_decision",
            validated_arguments=validated,
            approval_id=None,
            execution_performed=False,
        )

    def _result(
        self,
        decision,
        *,
        validated: Mapping[str, Any] | None,
        approval_id: str | None,
    ) -> GatewayResult:
        status = {
            Decision.ALLOW: "prepared",
            Decision.DENY: "denied",
            Decision.REQUIRES_APPROVAL: "requires_approval",
        }[decision.decision]
        return GatewayResult(
            status=status,
            tool_id=decision.tool_id,
            decision=decision.decision.value,
            reason=decision.reason,
            validated_arguments=validated,
            approval_id=approval_id,
            execution_performed=False,
        )

    def _risk_for_audit(self, tool_id: str) -> str:
        tool = self._registry.find(tool_id)
        if tool is None:
            return ""
        return tool.risk_level.value
