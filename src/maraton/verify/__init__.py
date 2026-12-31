"""Bağımsız doğrulama istemcisi.

Rust Verification Engine tek güvenilir otoritedir.
Python model çıktısı, collector kimliği veya dış JSON ile Verified üretemez.
"""

from maraton.verify.engine import VerificationEngine, VerificationRejected
from maraton.verify.models import (
    Evidence,
    VerificationRequest,
    VerificationResult,
    VerificationRule,
    VerificationStatus,
)

__all__ = [
    "Evidence",
    "VerificationEngine",
    "VerificationRejected",
    "VerificationRequest",
    "VerificationResult",
    "VerificationRule",
    "VerificationStatus",
]
