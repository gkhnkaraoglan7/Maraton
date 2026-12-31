from __future__ import annotations

from datetime import timedelta

import pytest

from maraton.policy.approval import (
    Approval,
    ApprovalError,
    DenyAllApprovalProvider,
    InMemoryApprovalProvider,
    hash_arguments,
    utc_now,
    verify_approval,
)


def _approval(**overrides) -> Approval:
    now = utc_now()
    data = {
        "tool_id": "observe.status",
        "arguments_hash": hash_arguments({"path": "a.txt"}),
        "issued_at": now,
        "expires_at": now + timedelta(minutes=5),
        "approval_id": "appr-1",
        "single_use": True,
    }
    data.update(overrides)
    return Approval(**data)


def test_valid_approval_matches_same_arguments() -> None:
    provider = InMemoryApprovalProvider()
    provider.issue(_approval())
    verified = verify_approval(
        provider=provider,
        approval_id="appr-1",
        tool_id="observe.status",
        arguments={"path": "a.txt"},
    )
    assert verified.approval_id == "appr-1"


def test_changed_arguments_invalidate_approval() -> None:
    provider = InMemoryApprovalProvider()
    provider.issue(_approval())
    with pytest.raises(ApprovalError, match="argüman"):
        verify_approval(
            provider=provider,
            approval_id="appr-1",
            tool_id="observe.status",
            arguments={"path": "b.txt"},
        )


def test_expired_approval_rejected() -> None:
    provider = InMemoryApprovalProvider()
    now = utc_now()
    provider.issue(
        _approval(issued_at=now - timedelta(minutes=10), expires_at=now - timedelta(seconds=1))
    )
    with pytest.raises(ApprovalError, match="süresi"):
        verify_approval(
            provider=provider,
            approval_id="appr-1",
            tool_id="observe.status",
            arguments={"path": "a.txt"},
        )


def test_missing_provider_denies() -> None:
    with pytest.raises(ApprovalError, match="sağlayıcısı yok"):
        verify_approval(
            provider=None,
            approval_id="appr-1",
            tool_id="observe.status",
            arguments={"path": "a.txt"},
        )


def test_deny_all_provider_rejects() -> None:
    with pytest.raises(ApprovalError, match="bulunamadı"):
        verify_approval(
            provider=DenyAllApprovalProvider(),
            approval_id="appr-1",
            tool_id="observe.status",
            arguments={"path": "a.txt"},
        )
