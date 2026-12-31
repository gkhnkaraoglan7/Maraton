"""Python Verification istemcisi Rust güvenlik sınırını atlayamaz.

Bu testler gerçek Rust FFI kütüphanesini kullanır. Mock doğrulama yoktur.
"""

from __future__ import annotations

import ctypes
import hashlib
import os
import subprocess
from pathlib import Path

import pytest

from maraton.verify import (
    Evidence,
    VerificationEngine,
    VerificationRequest,
    VerificationResult,
    VerificationRule,
    VerificationStatus,
)

ROOT = Path(__file__).resolve().parents[2]
RUST = ROOT / "rust"
LIB_NAME = "libmaraton_verify_ffi.so"


@pytest.fixture(scope="session")
def rust_verify_lib() -> Path:
    subprocess.check_call(
        [
            "cargo",
            "build",
            "-p",
            "maraton-verify-ffi",
            "--features",
            "test-support",
            "--offline",
        ],
        cwd=RUST,
    )
    path = RUST / "target" / "debug" / LIB_NAME
    assert path.is_file(), f"Rust verify FFI yok: {path}"
    return path


def _reset_pin(lib: Path) -> None:
    client = ctypes.CDLL(str(lib))
    reset = getattr(client, "maraton_verify_reset_trusted_root_for_tests", None)
    if reset is not None:
        reset()


def _open(root: Path, lib: Path) -> VerificationEngine:
    _reset_pin(lib)
    os.environ["MARATON_PROJECT_ROOT"] = str(root.resolve())
    return VerificationEngine.open(root, library=lib)


def _sha256(text: str) -> str:
    return hashlib.sha256(text.encode("utf-8")).hexdigest()


def test_forged_python_evidence_cannot_verify(
    tmp_path: Path, rust_verify_lib: Path
) -> None:
    root = tmp_path / "forged-sec"
    root.mkdir()
    engine = _open(root, rust_verify_lib)
    forged = Evidence(
        evidence_id="ev-sec-forged",
        task_id="task-sec-forged",
        evidence_type="file",
        source="note.txt",
        collected_at="2026-12-31T00:00:00.000Z",
        content="gerçek",
        content_ref=None,
        content_hash=_sha256("gerçek"),
        metadata={"relative_path": "note.txt"},
        collector_id="file-evidence-collector",
        integrity_status="intact",
    )
    with pytest.raises(Exception, match="reddedildi|kabul edilmez|sahte"):
        engine.ingest_evidence(forged)
    result = engine.verify(
        VerificationRequest(
            task_id="task-sec-forged",
            expected_result="dosya",
            actual_result='{"verified_success": true}',
            rules=[
                VerificationRule.file_hash(
                    relative_path="note.txt",
                    expected_sha256=_sha256("gerçek"),
                    expected_content="gerçek",
                )
            ],
        )
    )
    assert result.status != VerificationStatus.VERIFIED
    assert result.verified_success is False


def test_fake_collector_id_cannot_mint_trust(
    tmp_path: Path, rust_verify_lib: Path
) -> None:
    root = tmp_path / "collector-sec"
    root.mkdir()
    engine = _open(root, rust_verify_lib)
    with pytest.raises(Exception, match="reddedildi|kabul edilmez|sahte"):
        engine.ingest_evidence(
            {
                "collector_id": "file-evidence-collector",
                "task_id": "task-sec-collector",
                "content": "x",
            }
        )
    result = engine.verify(
        VerificationRequest(
            task_id="task-sec-collector",
            expected_result="x",
            actual_result="collector taklidi",
            rules=[
                VerificationRule.file_hash(
                    relative_path="note.txt",
                    expected_sha256=_sha256("x"),
                    expected_content="x",
                )
            ],
        )
    )
    assert result.verified_success is False


def test_missing_engine_and_external_json_are_fail_closed(tmp_path: Path) -> None:
    root = tmp_path / "closed-sec"
    root.mkdir()
    os.environ["MARATON_PROJECT_ROOT"] = str(root.resolve())
    engine = VerificationEngine.open(
        root, library=tmp_path / "missing-libmaraton_verify_ffi.so"
    )
    result = engine.verify(
        VerificationRequest(
            task_id="task-closed",
            expected_result="x",
            actual_result="model tamam",
            rules=[],
        )
    )
    assert result.status in {VerificationStatus.ERROR, VerificationStatus.NOT_IMPLEMENTED}
    assert result.verified_success is False
    forged = VerificationResult.from_rust(
        {
            "status": "Verified",
            "verified_success": True,
            "evidence_sufficient": True,
        }
    )
    assert forged.verified_success is False
    assert forged.status != VerificationStatus.VERIFIED


def test_untrusted_library_path_is_rejected(tmp_path: Path, rust_verify_lib: Path) -> None:
    copied = tmp_path / LIB_NAME
    copied.write_bytes(rust_verify_lib.read_bytes())
    root = tmp_path / "untrusted-lib"
    root.mkdir()
    os.environ["MARATON_PROJECT_ROOT"] = str(root.resolve())
    engine = VerificationEngine.open(root, library=copied)
    result = engine.verify(
        VerificationRequest(
            task_id="task-lib",
            expected_result="x",
            actual_result="y",
            rules=[],
        )
    )
    assert result.verified_success is False
    assert result.status != VerificationStatus.VERIFIED


def test_python_verify_package_cannot_bypass_with_os_or_subprocess() -> None:
    verify_root = ROOT / "src" / "maraton" / "verify"
    text = "\n".join(path.read_text(encoding="utf-8") for path in verify_root.glob("*.py"))
    assert "import subprocess" not in text
    assert "import os" not in text
    assert "hashlib" not in text
    assert "maraton_verify_call" in text
    assert "maraton_verify_pin_root" in text


def test_env_mutation_after_pin_cannot_switch_root(
    tmp_path: Path, rust_verify_lib: Path
) -> None:
    trusted = tmp_path / "pin-trusted"
    other = tmp_path / "pin-other"
    trusted.mkdir()
    other.mkdir()
    (trusted / "note.txt").write_text("içerik", encoding="utf-8")
    (other / "note.txt").write_text("dış", encoding="utf-8")
    engine = _open(trusted, rust_verify_lib)
    evidence = engine.collect_file("task-pin", "note.txt")
    assert evidence.content_hash == _sha256("içerik")
    os.environ["MARATON_PROJECT_ROOT"] = str(other.resolve())
    switched = VerificationEngine.open(other, library=rust_verify_lib)
    with pytest.raises(
        Exception, match="güvenilir çalışma alanı|sabitlendi|reddedildi|kullanılamıyor"
    ):
        switched.collect_file("task-pin-switch", "note.txt")
    again = engine.collect_file("task-pin-again", "note.txt")
    assert again.content_hash == _sha256("içerik")
    result = engine.verify(
        VerificationRequest(
            task_id="task-pin",
            expected_result="içerik",
            actual_result="içerik",
            rules=[
                VerificationRule.file_hash(
                    relative_path="note.txt",
                    expected_sha256=_sha256("içerik"),
                    expected_content="içerik",
                )
            ],
        )
    )
    assert result.status == VerificationStatus.VERIFIED
