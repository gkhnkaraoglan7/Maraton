"""Tool Registry veri modelleri."""

from __future__ import annotations

from copy import deepcopy
from dataclasses import dataclass
from typing import Any, Mapping

from maraton.policy.models import IdempotencyBehavior, RiskLevel


class ToolDefinitionError(ValueError):
    """Araç tanımı geçersiz."""


@dataclass(frozen=True)
class ToolDefinition:
    tool_id: str
    name: str
    description: str
    input_schema: Mapping[str, Any]
    output_schema: Mapping[str, Any]
    permissions: tuple[str, ...]
    risk_level: RiskLevel
    timeout_seconds: float
    enabled: bool
    verification_method: str
    idempotency_behavior: IdempotencyBehavior

    def public_copy(self) -> ToolDefinition:
        return ToolDefinition(
            tool_id=self.tool_id,
            name=self.name,
            description=self.description,
            input_schema=deepcopy(dict(self.input_schema)),
            output_schema=deepcopy(dict(self.output_schema)),
            permissions=tuple(self.permissions),
            risk_level=self.risk_level,
            timeout_seconds=self.timeout_seconds,
            enabled=self.enabled,
            verification_method=self.verification_method,
            idempotency_behavior=self.idempotency_behavior,
        )


@dataclass(frozen=True)
class GatewayResult:
    status: str
    tool_id: str
    decision: str
    reason: str
    validated_arguments: Mapping[str, Any] | None
    approval_id: str | None
    execution_performed: bool
