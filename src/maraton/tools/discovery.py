"""Model araç keşfi. Policy Engine kararını kullanır; yürütme yapmaz."""

from __future__ import annotations

from copy import deepcopy
from dataclasses import dataclass
from typing import Any, Mapping

from maraton.policy.engine import PolicyEngine
from maraton.policy.models import CallContext, Decision, RiskLevel
from maraton.tools.registry import ToolRegistry


@dataclass(frozen=True)
class ModelToolView:
    """Modelin görebileceği sınırlı araç görünümü.

    Risk, izin, onay ve enabled alanları modele verilmez.
    Bu görünüm yürütme izni değildir.
    """

    tool_id: str
    name: str
    description: str
    input_schema: Mapping[str, Any]


def discover_tools_for_model(
    *,
    registry: ToolRegistry,
    policy: PolicyEngine,
    granted_permissions: frozenset[str] | set[str] | tuple[str, ...] = (),
    policy_scope: frozenset[RiskLevel] | None = None,
) -> tuple[ModelToolView, ...]:
    """Policy Engine'in reddetmeyeceği kayıtlı araçları listeler.

    Onay kimliği keşif sırasında verilmez. Onay gerektiren bir araç,
    onay mekanizması var diye otomatik kullanılabilir sayılmaz.
    Listeye girmek yürütme izni değildir.
    """

    context = CallContext(
        granted_permissions=frozenset(granted_permissions),
        approval_id=None,
        policy_scope=policy_scope,
    )
    visible: list[ModelToolView] = []
    for tool_id in registry.registered_ids():
        tool = registry.find(tool_id)
        if tool is None:
            continue
        try:
            decision = policy.evaluate(tool_id=tool.tool_id, tool=tool, context=context)
        except Exception:
            continue
        if decision.decision is Decision.DENY:
            continue
        if decision.decision not in {Decision.ALLOW, Decision.REQUIRES_APPROVAL}:
            continue
        visible.append(
            ModelToolView(
                tool_id=tool.tool_id,
                name=tool.name,
                description=tool.description,
                input_schema=deepcopy(dict(tool.input_schema)),
            )
        )
    return tuple(visible)
