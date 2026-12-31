"""Python Verification istemcisi.

Karar ve kanıt üretimi Rust Verification Engine'dedir.
Bu modül ikinci bir doğrulama motoru değildir.
"""

from __future__ import annotations

import ctypes
import json
from pathlib import Path
from typing import Any

from maraton.verify.models import (
    Evidence,
    VerificationRequest,
    VerificationResult,
    VerificationStatus,
    _RUST_RESULT_SEAL,
)

LIB_NAME = "libmaraton_verify_ffi.so"


class VerificationRejected(RuntimeError):
    """Sahte veya dış kanıt Rust motoru tarafından reddedildi."""


class VerificationEngine:
    def __init__(
        self,
        root: Path,
        *,
        library: Path | None = None,
        allow_browser_loopback_for_tests: bool = False,
    ) -> None:
        self._root = Path(root)
        self._library = Path(library) if library is not None else _default_library()
        self._allow_browser_loopback_for_tests = allow_browser_loopback_for_tests
        self._client = None
        if self._library is not None and self._library.is_file():
            self._client = _RustClient(self._library)

    @classmethod
    def open(
        cls,
        root: Path | str,
        *,
        library: Path | str | None = None,
        allow_browser_loopback_for_tests: bool = False,
    ) -> VerificationEngine:
        return cls(
            Path(root),
            library=Path(library) if library is not None else None,
            allow_browser_loopback_for_tests=allow_browser_loopback_for_tests,
        )

    def collect_file(self, task_id: str, relative_path: str) -> Evidence:
        payload = self._call(
            {
                "op": "collect_file",
                "task_id": task_id,
                "relative_path": relative_path,
            }
        )
        return Evidence.from_rust(payload["evidence"])

    def collect_command(
        self,
        task_id: str,
        *,
        executable: str,
        argv: list[str] | None = None,
    ) -> Evidence:
        payload = self._call(
            {
                "op": "collect_command",
                "task_id": task_id,
                "executable": executable,
                "argv": list(argv or []),
            }
        )
        return Evidence.from_rust(payload["evidence"])

    def collect_browser(self, task_id: str, url: str) -> Evidence:
        payload = self._call(
            {
                "op": "collect_browser",
                "task_id": task_id,
                "url": url,
                "allow_loopback_for_tests": self._allow_browser_loopback_for_tests,
            }
        )
        return Evidence.from_rust(payload["evidence"])

    def ingest_evidence(self, evidence: Evidence | dict[str, Any]) -> Evidence:
        body = evidence if isinstance(evidence, dict) else evidence.__dict__
        self._call({"op": "ingest_evidence", "evidence": body}, expect_ok=True)
        raise VerificationRejected(
            "Python kanıtı Rust Verification Engine tarafından reddedildi"
        )

    def verify(self, request: VerificationRequest) -> VerificationResult:
        if self._client is None:
            return VerificationResult.fail_closed(
                "Rust Verification Engine kullanılamıyor",
                VerificationStatus.ERROR,
            )
        try:
            payload = self._client.call(
                {
                    "op": "verify",
                    "root": str(self._root),
                    "request": request.to_rust(),
                }
            )
        except Exception as error:  # noqa: BLE001
            return VerificationResult.fail_closed(str(error), VerificationStatus.ERROR)
        if not payload.get("ok"):
            result = VerificationResult.from_rust(
                payload.get("result"), seal=_RUST_RESULT_SEAL
            )
            if result.status is VerificationStatus.VERIFIED:
                return VerificationResult.fail_closed(
                    str(payload.get("error") or "doğrulama başarısız")
                )
            return result
        return VerificationResult.from_rust(
            payload.get("result"), seal=_RUST_RESULT_SEAL
        )

    def audit_records(self) -> list[dict[str, Any]]:
        payload = self._call({"op": "audit_records"})
        records = payload.get("records") or []
        return [dict(item) for item in records]

    def _call(self, body: dict[str, Any], *, expect_ok: bool = True) -> dict[str, Any]:
        if self._client is None:
            raise VerificationRejected("Rust Verification Engine kullanılamıyor")
        request = {"root": str(self._root), **body}
        payload = self._client.call(request)
        if expect_ok and not payload.get("ok"):
            raise VerificationRejected(str(payload.get("error") or "işlem reddedildi"))
        return payload


class _RustClient:
    def __init__(self, library: Path | None) -> None:
        path = Path(library) if library is not None else None
        if path is None or not path.is_file() or path.name != LIB_NAME:
            raise FileNotFoundError("Rust verify FFI kütüphanesi yok")
        self._lib = ctypes.CDLL(str(path))
        self._lib.maraton_verify_call.argtypes = [ctypes.c_char_p]
        self._lib.maraton_verify_call.restype = ctypes.c_void_p
        self._lib.maraton_verify_free.argtypes = [ctypes.c_void_p]
        self._lib.maraton_verify_free.restype = None

    def call(self, payload: dict[str, Any]) -> dict[str, Any]:
        encoded = json.dumps(payload, ensure_ascii=False).encode("utf-8")
        pointer = self._lib.maraton_verify_call(encoded)
        if not pointer:
            raise RuntimeError("Rust doğrulama yanıtı boş")
        try:
            raw = ctypes.cast(pointer, ctypes.c_char_p).value
            if raw is None:
                raise RuntimeError("Rust doğrulama yanıtı okunamadı")
            return json.loads(raw.decode("utf-8"))
        finally:
            self._lib.maraton_verify_free(pointer)


def _default_library() -> Path | None:
    root = Path(__file__).resolve().parents[3]
    for candidate in (
        root / "rust" / "target" / "release" / LIB_NAME,
        root / "rust" / "target" / "debug" / LIB_NAME,
    ):
        if candidate.is_file():
            return candidate
    return None
