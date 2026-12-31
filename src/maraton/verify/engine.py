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
)

LIB_NAME = "libmaraton_verify_ffi.so"
ABI_VERSION = 1
MAX_RESPONSE_BYTES = 8 * 1024 * 1024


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
            try:
                client = _RustClient(self._library)
                client.pin_root(self._root)
                self._client = client
            except (FileNotFoundError, OSError, ValueError, RuntimeError):
                self._client = None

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

    def collect_gui(self, task_id: str) -> Evidence:
        payload = self._call(
            {
                "op": "collect_gui",
                "task_id": task_id,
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
            result = _result_from_ffi(payload.get("result"))
            if result.status is VerificationStatus.VERIFIED:
                return VerificationResult.fail_closed(
                    str(payload.get("error") or "doğrulama başarısız")
                )
            return result
        return _result_from_ffi(payload.get("result"))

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
        resolved = path.resolve()
        allowed_root = Path(__file__).resolve().parents[3] / "rust" / "target"
        if allowed_root not in resolved.parents:
            raise FileNotFoundError("Rust verify FFI kütüphanesi güvenilir derleme yolunda değil")
        self._lib = ctypes.CDLL(str(resolved))
        if (
            not hasattr(self._lib, "maraton_verify_abi_version")
            or not hasattr(self._lib, "maraton_verify_free")
            or not hasattr(self._lib, "maraton_verify_pin_root")
        ):
            raise FileNotFoundError("Rust verify FFI ABI sürümü yok")
        self._lib.maraton_verify_abi_version.argtypes = []
        self._lib.maraton_verify_abi_version.restype = ctypes.c_uint32
        if int(self._lib.maraton_verify_abi_version()) != ABI_VERSION:
            raise FileNotFoundError("Rust verify FFI ABI sürümü uyumsuz")
        self._lib.maraton_verify_call.argtypes = [ctypes.c_char_p]
        self._lib.maraton_verify_call.restype = ctypes.c_void_p
        self._lib.maraton_verify_free.argtypes = [ctypes.c_void_p]
        self._lib.maraton_verify_free.restype = None
        self._lib.maraton_verify_pin_root.argtypes = [ctypes.c_char_p]
        self._lib.maraton_verify_pin_root.restype = ctypes.c_int

    def pin_root(self, root: Path) -> None:
        encoded = str(Path(root).resolve()).encode("utf-8")
        if int(self._lib.maraton_verify_pin_root(encoded)) != 0:
            raise RuntimeError("güvenilir kök sabitlenemedi")

    def call(self, payload: dict[str, Any]) -> dict[str, Any]:
        encoded = json.dumps(payload, ensure_ascii=False).encode("utf-8")
        pointer = self._lib.maraton_verify_call(encoded)
        if not pointer:
            raise RuntimeError("Rust doğrulama yanıtı boş")
        try:
            raw = ctypes.cast(pointer, ctypes.c_char_p).value
            if raw is None:
                raise RuntimeError("Rust doğrulama yanıtı okunamadı")
            if len(raw) > MAX_RESPONSE_BYTES:
                raise RuntimeError("Rust doğrulama yanıtı boyut sınırını aşıyor")
            parsed = json.loads(raw.decode("utf-8"))
            if not isinstance(parsed, dict):
                raise RuntimeError("Rust doğrulama yanıtı nesne değil")
            return parsed
        finally:
            self._lib.maraton_verify_free(pointer)


def _result_from_ffi(payload: dict[str, Any] | None) -> VerificationResult:
    data = payload or {}
    raw_status = str(data.get("status") or "")
    try:
        status = VerificationStatus(raw_status)
    except ValueError:
        return VerificationResult.fail_closed("Rust doğrulama durumu okunamadı")
    verified = status is VerificationStatus.VERIFIED and bool(data.get("verified_success"))
    if not verified:
        return VerificationResult(
            status=status,
            evidence_sufficient=False,
            verified_success=False,
            reason=str(data.get("reason") or ""),
            evidence_ids=[str(item) for item in data.get("evidence_ids") or []],
        )
    # VerificationResult.__post_init__ kamu kurulumunda Verified'i reddeder.
    # FFI yolu bu yüzden nesneyi mühürsüz kurup alanları yalnızca burada doldurur.
    result = object.__new__(VerificationResult)
    object.__setattr__(result, "status", VerificationStatus.VERIFIED)
    object.__setattr__(result, "evidence_sufficient", bool(data.get("evidence_sufficient")))
    object.__setattr__(result, "verified_success", True)
    object.__setattr__(result, "reason", str(data.get("reason") or ""))
    object.__setattr__(
        result,
        "evidence_ids",
        [str(item) for item in data.get("evidence_ids") or []],
    )
    return result


def _default_library() -> Path | None:
    root = Path(__file__).resolve().parents[3]
    candidate = root / "rust" / "target" / "release" / LIB_NAME
    if candidate.is_file():
        return candidate
    return None
