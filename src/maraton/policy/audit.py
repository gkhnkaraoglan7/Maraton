"""Güvenli karar denetim kaydı. Ham argüman yazılmaz."""

from __future__ import annotations

from dataclasses import dataclass
from datetime import datetime, timezone
from typing import Protocol


@dataclass(frozen=True)
class AuditRecord:
    timestamp: str
    tool_id: str
    decision: str
    risk_level: str
    reason: str
    approval_required: bool
    execution_performed: bool


class AuditSink(Protocol):
    def write(self, record: AuditRecord) -> None:
        """Karar kaydını saklar."""


class InMemoryAuditSink:
    def __init__(self) -> None:
        self.records: list[AuditRecord] = []

    def write(self, record: AuditRecord) -> None:
        self.records.append(record)


def build_audit_record(
    *,
    tool_id: str,
    decision: str,
    risk_level: str,
    reason: str,
    approval_required: bool,
    execution_performed: bool,
) -> AuditRecord:
    return AuditRecord(
        timestamp=datetime.now(timezone.utc).isoformat(),
        tool_id=tool_id,
        decision=decision,
        risk_level=risk_level,
        reason=reason,
        approval_required=approval_required,
        execution_performed=execution_performed,
    )
