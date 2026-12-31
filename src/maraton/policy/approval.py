"""Onay modeli ve doğrulama arayüzü.

Bir Python nesnesinin varlığı onay kanıtı değildir. Doğrulama yalnızca
kayıtlı sağlayıcı üzerinden yapılır.
"""

from __future__ import annotations

import hashlib
import json
from dataclasses import dataclass
from datetime import datetime, timezone
from typing import Protocol


class ApprovalError(ValueError):
    """Onay doğrulanamadı."""


def hash_arguments(arguments: object) -> str:
    try:
        payload = json.dumps(
            arguments,
            sort_keys=True,
            separators=(",", ":"),
            ensure_ascii=True,
        )
    except (TypeError, ValueError) as exc:
        raise ApprovalError("argümanlar kanonik olarak özetlenemedi") from exc
    return hashlib.sha256(payload.encode("utf-8")).hexdigest()


def utc_now() -> datetime:
    return datetime.now(timezone.utc)


@dataclass(frozen=True)
class Approval:
    tool_id: str
    arguments_hash: str
    issued_at: datetime
    expires_at: datetime
    approval_id: str
    single_use: bool


class ApprovalProvider(Protocol):
    def get(self, approval_id: str) -> Approval | None:
        """Kayıtlı onayı döndürür. Yoksa None."""

    def consume(self, approval_id: str) -> None:
        """Tek kullanımlık onayı tüketir."""


class DenyAllApprovalProvider:
    """Üretim varsayılanı: sağlayıcı yoksa onay doğrulanamaz."""

    def get(self, approval_id: str) -> Approval | None:
        return None

    def consume(self, approval_id: str) -> None:
        return None


class InMemoryApprovalProvider:
    """Testler için sahte onay sağlayıcısı. Üretim arayüzü değildir."""

    def __init__(self) -> None:
        self._approvals: dict[str, Approval] = {}
        self._consumed: set[str] = set()

    def issue(self, approval: Approval) -> None:
        self._approvals[approval.approval_id] = approval

    def get(self, approval_id: str) -> Approval | None:
        return self._approvals.get(approval_id)

    def consume(self, approval_id: str) -> None:
        self._consumed.add(approval_id)

    def is_consumed(self, approval_id: str) -> bool:
        return approval_id in self._consumed


def verify_approval(
    *,
    provider: ApprovalProvider | None,
    approval_id: str | None,
    tool_id: str,
    arguments: object,
    now: datetime | None = None,
) -> Approval:
    if provider is None:
        raise ApprovalError("onay sağlayıcısı yok")
    if not approval_id:
        raise ApprovalError("onay kimliği yok")
    approval = provider.get(approval_id)
    if approval is None:
        raise ApprovalError("onay bulunamadı")
    if not isinstance(approval, Approval):
        raise ApprovalError("onay kaydı geçersiz")
    if approval.approval_id != approval_id:
        raise ApprovalError("onay kimliği uyuşmuyor")
    if approval.tool_id != tool_id:
        raise ApprovalError("onay başka bir araç için")
    expected_hash = hash_arguments(arguments)
    if approval.arguments_hash != expected_hash:
        raise ApprovalError("onay argümanları uyuşmuyor")
    current = now or utc_now()
    if approval.issued_at.tzinfo is None or approval.expires_at.tzinfo is None:
        raise ApprovalError("onay zamanı doğrulanamadı")
    if approval.issued_at > current:
        raise ApprovalError("onay henüz geçerli değil")
    if current >= approval.expires_at:
        raise ApprovalError("onay süresi dolmuş")
    consumed = getattr(provider, "is_consumed", None)
    if approval.single_use and callable(consumed) and consumed(approval_id):
        raise ApprovalError("onay daha önce kullanılmış")
    if approval.single_use and not callable(consumed):
        # Sağlayıcı tüketim durumunu bildirmiyorsa tek kullanımlık onay
        # güvenli biçimde doğrulanamaz.
        raise ApprovalError("tek kullanımlık onay durumu doğrulanamadı")
    return approval
