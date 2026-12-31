"""Python/Rust Verification veri sözleşmesi.

Bu tipler taşıyıcıdır. Verified kararı yalnızca Rust motorundan gelir.
"""

from __future__ import annotations

from dataclasses import dataclass, field
from enum import Enum
from typing import Any

# Yalnızca Rust FFI yanıtını okuyan motor bu mührü kullanır.
# Python çağıranı VerificationResult kurarak Verified üretemez.
_RUST_RESULT_SEAL = object()


class VerificationStatus(str, Enum):
    VERIFIED = "Verified"
    FAILED = "Failed"
    INSUFFICIENT_EVIDENCE = "InsufficientEvidence"
    NOT_IMPLEMENTED = "NotImplemented"
    ERROR = "Error"


@dataclass(frozen=True)
class Evidence:
    evidence_id: str
    task_id: str
    evidence_type: str
    source: str
    collected_at: str
    content: str | None
    content_ref: str | None
    content_hash: str
    metadata: dict[str, Any]
    collector_id: str
    integrity_status: str

    @classmethod
    def from_rust(cls, payload: dict[str, Any]) -> Evidence:
        return cls(
            evidence_id=str(payload.get("evidence_id") or ""),
            task_id=str(payload.get("task_id") or ""),
            evidence_type=str(payload.get("evidence_type") or ""),
            source=str(payload.get("source") or ""),
            collected_at=str(payload.get("collected_at") or ""),
            content=payload.get("content"),
            content_ref=payload.get("content_ref"),
            content_hash=str(payload.get("content_hash") or ""),
            metadata=dict(payload.get("metadata") or {}),
            collector_id=str(payload.get("collector_id") or ""),
            integrity_status=str(payload.get("integrity_status") or ""),
        )


@dataclass(frozen=True)
class VerificationRule:
    kind: str
    payload: dict[str, Any]

    @classmethod
    def file_hash(
        cls,
        *,
        relative_path: str,
        expected_sha256: str,
        expected_content: str | None = None,
    ) -> VerificationRule:
        return cls(
            "FileHash",
            {
                "relative_path": relative_path,
                "expected_sha256": expected_sha256,
                "expected_content": expected_content,
            },
        )

    @classmethod
    def command_output(
        cls,
        *,
        expected_exit_code: int,
        stdout_contains: str | None = None,
    ) -> VerificationRule:
        return cls(
            "CommandOutput",
            {
                "expected_exit_code": expected_exit_code,
                "stdout_contains": stdout_contains,
            },
        )

    @classmethod
    def browser_snapshot(cls, *, expected_url: str) -> VerificationRule:
        return cls("BrowserSnapshot", {"expected_url": expected_url})

    @classmethod
    def gui_state(cls, *, expected_window: str) -> VerificationRule:
        return cls("GuiState", {"expected_window": expected_window})

    def to_rust(self) -> dict[str, Any]:
        return {self.kind: dict(self.payload)}


@dataclass(frozen=True)
class VerificationRequest:
    task_id: str
    expected_result: str
    actual_result: str
    rules: list[VerificationRule] = field(default_factory=list)
    evidence_ids: list[str] = field(default_factory=list)

    def to_rust(self) -> dict[str, Any]:
        return {
            "task_id": self.task_id,
            "expected_result": self.expected_result,
            "actual_result": self.actual_result,
            "evidence_ids": list(self.evidence_ids),
            "rules": [rule.to_rust() for rule in self.rules],
        }


@dataclass(frozen=True)
class VerificationResult:
    status: VerificationStatus
    evidence_sufficient: bool
    verified_success: bool
    reason: str
    evidence_ids: list[str]
    _seal: object | None = field(default=None, repr=False, compare=False)

    def __post_init__(self) -> None:
        minted = (
            self.status is VerificationStatus.VERIFIED
            or self.verified_success
            or self.evidence_sufficient
        )
        if minted and self._seal is not _RUST_RESULT_SEAL:
            object.__setattr__(self, "status", VerificationStatus.ERROR)
            object.__setattr__(self, "evidence_sufficient", False)
            object.__setattr__(self, "verified_success", False)
            if not self.reason:
                object.__setattr__(
                    self,
                    "reason",
                    "Python Verified üretemez",
                )

    @classmethod
    def from_rust(
        cls,
        payload: dict[str, Any] | None,
        *,
        seal: object | None = None,
    ) -> VerificationResult:
        if seal is not _RUST_RESULT_SEAL:
            return cls.fail_closed("dış JSON Verified üretemez")
        data = payload or {}
        raw_status = str(data.get("status") or "")
        try:
            status = VerificationStatus(raw_status)
        except ValueError:
            return cls.fail_closed("Rust doğrulama durumu okunamadı")
        verified = status is VerificationStatus.VERIFIED and bool(
            data.get("verified_success")
        )
        return cls(
            status=status,
            evidence_sufficient=verified and bool(data.get("evidence_sufficient")),
            verified_success=verified,
            reason=str(data.get("reason") or ""),
            evidence_ids=[str(item) for item in data.get("evidence_ids") or []],
            _seal=_RUST_RESULT_SEAL,
        )

    @classmethod
    def fail_closed(
        cls,
        reason: str,
        status: VerificationStatus = VerificationStatus.ERROR,
    ) -> VerificationResult:
        if status is VerificationStatus.VERIFIED:
            status = VerificationStatus.ERROR
        return cls(
            status=status,
            evidence_sufficient=False,
            verified_success=False,
            reason=reason,
            evidence_ids=[],
            _seal=_RUST_RESULT_SEAL,
        )
