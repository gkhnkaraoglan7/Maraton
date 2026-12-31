"""Merkezi Tool Registry. Tanımlar değiştirilemez kopyalar olarak sunulur."""

from __future__ import annotations

from copy import deepcopy
from typing import Any, Mapping

from maraton.policy.models import IdempotencyBehavior, RiskLevel
from maraton.tools.models import ToolDefinition, ToolDefinitionError
from maraton.tools.schema_validator import SchemaError, validate_schema_definition


class ToolNotFoundError(KeyError):
    """Bilinmeyen araç."""


class ToolRegistry:
    def __init__(self) -> None:
        self._tools: dict[str, ToolDefinition] = {}

    def register(
        self,
        *,
        tool_id: str,
        name: str,
        description: str,
        input_schema: Mapping[str, Any],
        output_schema: Mapping[str, Any],
        permissions: tuple[str, ...] | list[str],
        risk_level: RiskLevel | str,
        timeout_seconds: float,
        verification_method: str,
        idempotency_behavior: IdempotencyBehavior | str,
        enabled: bool = False,
    ) -> ToolDefinition:
        if not isinstance(tool_id, str) or not tool_id.strip():
            raise ToolDefinitionError("tool_id zorunludur")
        if tool_id in self._tools:
            raise ToolDefinitionError(f"tool_id zaten kayıtlı: {tool_id}")
        parsed_risk = RiskLevel.parse(risk_level)
        if parsed_risk is None:
            raise ToolDefinitionError("geçersiz risk_level")
        parsed_idempotency = IdempotencyBehavior.parse(idempotency_behavior)
        if parsed_idempotency is None:
            raise ToolDefinitionError("geçersiz idempotency_behavior")
        if not isinstance(timeout_seconds, (int, float)) or isinstance(
            timeout_seconds, bool
        ):
            raise ToolDefinitionError("timeout_seconds sayı olmalıdır")
        if timeout_seconds <= 0:
            raise ToolDefinitionError("timeout_seconds pozitif olmalıdır")
        if not isinstance(permissions, (list, tuple)) or any(
            not isinstance(item, str) or not item for item in permissions
        ):
            raise ToolDefinitionError("permissions string listesi olmalıdır")
        try:
            validate_schema_definition(input_schema)
            validate_schema_definition(output_schema)
        except SchemaError as exc:
            raise ToolDefinitionError(str(exc)) from exc

        # Yeni kayıt varsayılan olarak kapalıdır. enabled=True yalnızca
        # açık test etkinleştirmesiyle register sonrası yapılmalıdır.
        stored = ToolDefinition(
            tool_id=tool_id,
            name=name,
            description=description,
            input_schema=deepcopy(dict(input_schema)),
            output_schema=deepcopy(dict(output_schema)),
            permissions=tuple(permissions),
            risk_level=parsed_risk,
            timeout_seconds=float(timeout_seconds),
            enabled=False,
            verification_method=verification_method,
            idempotency_behavior=parsed_idempotency,
        )
        self._tools[tool_id] = stored
        if enabled:
            return self.enable_for_tests(tool_id)
        return stored.public_copy()

    def enable_for_tests(self, tool_id: str) -> ToolDefinition:
        current = self.get(tool_id)
        enabled = ToolDefinition(
            tool_id=current.tool_id,
            name=current.name,
            description=current.description,
            input_schema=deepcopy(dict(current.input_schema)),
            output_schema=deepcopy(dict(current.output_schema)),
            permissions=current.permissions,
            risk_level=current.risk_level,
            timeout_seconds=current.timeout_seconds,
            enabled=True,
            verification_method=current.verification_method,
            idempotency_behavior=current.idempotency_behavior,
        )
        self._tools[tool_id] = enabled
        return enabled.public_copy()

    def get(self, tool_id: str) -> ToolDefinition:
        try:
            return self._tools[tool_id].public_copy()
        except KeyError as exc:
            raise ToolNotFoundError(tool_id) from exc

    def find(self, tool_id: str) -> ToolDefinition | None:
        tool = self._tools.get(tool_id)
        return None if tool is None else tool.public_copy()

    def registered_ids(self) -> tuple[str, ...]:
        return tuple(self._tools)

    def list_enabled_for_model(self) -> tuple[ToolDefinition, ...]:
        """Yalnızca etkin kayıtları döndürür. Model kataloğu değildir.

        Modelin göreceği liste Policy Engine süzgecinden geçmelidir.
        """
        return tuple(
            tool.public_copy() for tool in self._tools.values() if tool.enabled
        )

    def replace_from_model(self, *_args: object, **_kwargs: object) -> None:
        raise ToolDefinitionError("model araç tanımını değiştiremez")

    def add_from_model(self, *_args: object, **_kwargs: object) -> None:
        raise ToolDefinitionError("model araç listesine kayıt ekleyemez")
