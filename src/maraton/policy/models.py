"""Policy Engine veri modelleri."""

from __future__ import annotations

from dataclasses import dataclass
from enum import Enum
from typing import Mapping


class RiskLevel(Enum):
    """Merkezi risk sınıfları. Sıra yükseldikçe etki artar."""

    OBSERVATION = "observation"
    PROJECT_CHANGE = "project_change"
    SYSTEM_CHANGE = "system_change"
    HOST_CONTROL = "host_control"
    EXTERNAL_EFFECT = "external_effect"
    DESTRUCTIVE = "destructive"
    BROWSER_INTERACTION = "browser_interaction"

    @classmethod
    def parse(cls, value: object) -> RiskLevel | None:
        if isinstance(value, cls):
            return value
        if not isinstance(value, str):
            return None
        try:
            return cls(value)
        except ValueError:
            return None


class Decision(Enum):
    ALLOW = "allow"
    DENY = "deny"
    REQUIRES_APPROVAL = "requires_approval"


class IdempotencyBehavior(Enum):
    IDEMPOTENT = "idempotent"
    CONDITIONAL = "conditional"
    NON_IDEMPOTENT = "non_idempotent"

    @classmethod
    def parse(cls, value: object) -> IdempotencyBehavior | None:
        if isinstance(value, cls):
            return value
        if not isinstance(value, str):
            return None
        try:
            return cls(value)
        except ValueError:
            return None


@dataclass(frozen=True)
class RiskPolicy:
    level: RiskLevel
    approval_required: bool
    enabled: bool
    preview_required: bool = False


@dataclass(frozen=True)
class PolicyConfig:
    version: str
    unknown_tools: str
    disabled_tools: str
    host_control: str
    external_agents: str
    direct_model_command_execution: bool
    bypass_paths_allowed: bool
    schema_validation_required: bool
    risks: Mapping[RiskLevel, RiskPolicy]
    approval_timeout_means: str
    approval_scope: str


@dataclass(frozen=True)
class PolicyDecision:
    decision: Decision
    reason: str
    tool_id: str
    risk_level: str
    required_permissions: tuple[str, ...]
    approval_required: bool
    policy_version: str


@dataclass(frozen=True)
class CallContext:
    """Çağrı anındaki güvenlik bağlamı.

    Model bu nesneyi politika kararına çeviremez. Risk ve izinler
    araç tanımından ve bu bağlamdaki verilmiş izinlerden okunur.
    """

    granted_permissions: frozenset[str]
    approval_id: str | None = None
    requested_risk_level: object = None
    raw_model_text: str | None = None
    policy_scope: frozenset[RiskLevel] | None = None
