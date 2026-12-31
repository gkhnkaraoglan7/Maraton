"""Python Verification istemcisi gerçek Rust motoruna bağlanır.

Mock doğrulama yoktur. Kanıt ve karar Rust Verification Engine'den gelir.
"""

from __future__ import annotations

import ctypes
import hashlib
import json
import os
import sqlite3
import subprocess
import threading
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path

import pytest

from maraton.verify import (
    Evidence,
    VerificationEngine,
    VerificationRequest,
    VerificationRule,
    VerificationStatus,
)

ROOT = Path(__file__).resolve().parents[2]
RUST = ROOT / "rust"
LIB_NAME = "libmaraton_verify_ffi.so"


def _lib_path() -> Path:
    return RUST / "target" / "debug" / LIB_NAME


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
    path = _lib_path()
    assert path.is_file(), f"Rust verify FFI yok: {path}"
    return path


def _reset_pin(lib: Path) -> None:
    client = ctypes.CDLL(str(lib))
    reset = getattr(client, "maraton_verify_reset_trusted_root_for_tests", None)
    if reset is not None:
        reset()


def _root(tmp_path: Path, name: str) -> Path:
    root = tmp_path / name
    root.mkdir()
    os.environ["MARATON_PROJECT_ROOT"] = str(root.resolve())
    return root


def _engine(root: Path, lib: Path) -> VerificationEngine:
    _reset_pin(lib)
    os.environ["MARATON_PROJECT_ROOT"] = str(root.resolve())
    return VerificationEngine.open(root, library=lib)


def _sha256(text: str) -> str:
    return hashlib.sha256(text.encode("utf-8")).hexdigest()


def _file_rule(relative_path: str, content: str) -> VerificationRule:
    return VerificationRule.file_hash(
        relative_path=relative_path,
        expected_sha256=_sha256(content),
        expected_content=content,
    )


class _PageHandler(BaseHTTPRequestHandler):
    def do_GET(self) -> None:  # noqa: N802
        body = (
            b"<html><head><title>probe</title></head>"
            b"<body><h1>MARATON form</h1></body></html>"
        )
        self.send_response(200)
        self.send_header("Content-Type", "text/html; charset=utf-8")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def log_message(self, format: str, *args: object) -> None:  # noqa: A003
        return


def test_python_verify_calls_real_rust_engine(
    tmp_path: Path, rust_verify_lib: Path
) -> None:
    root = _root(tmp_path, "rust-call")
    (root / "note.txt").write_text("hazır", encoding="utf-8")
    engine = _engine(root, rust_verify_lib)
    evidence = engine.collect_file("task-ok", "note.txt")
    assert evidence.task_id == "task-ok"
    assert evidence.collector_id == "file-evidence-collector"
    result = engine.verify(
        VerificationRequest(
            task_id="task-ok",
            expected_result="dosya hazır",
            actual_result="model tamam dedi",
            rules=[_file_rule("note.txt", "hazır")],
        )
    )
    assert result.status == VerificationStatus.VERIFIED
    assert result.verified_success is True
    assert result.evidence_sufficient is True


def test_real_file_hash_verification(tmp_path: Path, rust_verify_lib: Path) -> None:
    root = _root(tmp_path, "file-hash")
    (root / "out.txt").write_text("beklenen içerik", encoding="utf-8")
    engine = _engine(root, rust_verify_lib)
    engine.collect_file("task-file", "out.txt")
    ok = engine.verify(
        VerificationRequest(
            task_id="task-file",
            expected_result="dosya",
            actual_result="yazıldı",
            rules=[_file_rule("out.txt", "beklenen içerik")],
        )
    )
    assert ok.status == VerificationStatus.VERIFIED
    (root / "out.txt").write_text("değişti", encoding="utf-8")
    bad = engine.verify(
        VerificationRequest(
            task_id="task-file",
            expected_result="dosya",
            actual_result="yazıldı",
            rules=[_file_rule("out.txt", "beklenen içerik")],
        )
    )
    assert bad.status == VerificationStatus.FAILED
    assert bad.verified_success is False


def test_real_command_evidence_verification(
    tmp_path: Path, rust_verify_lib: Path
) -> None:
    root = _root(tmp_path, "command")
    engine = _engine(root, rust_verify_lib)
    evidence = engine.collect_command("task-cmd", executable="pwd", argv=[])
    assert evidence.evidence_type == "command_output"
    payload = json.loads(evidence.content or "{}")
    assert payload["tool_id"] == "terminal.run"
    assert payload["execution_status"] == "succeeded"
    result = engine.verify(
        VerificationRequest(
            task_id="task-cmd",
            expected_result="pwd",
            actual_result="çalıştı",
            rules=[
                VerificationRule.command_output(
                    expected_exit_code=0,
                    stdout_contains=str(root),
                )
            ],
        )
    )
    assert result.status == VerificationStatus.VERIFIED
    assert result.verified_success is True


def test_real_browser_evidence_verification(
    tmp_path: Path, rust_verify_lib: Path
) -> None:
    root = _root(tmp_path, "browser")
    server = ThreadingHTTPServer(("127.0.0.1", 0), _PageHandler)
    thread = threading.Thread(target=server.serve_forever, daemon=True)
    thread.start()
    url = f"http://127.0.0.1:{server.server_address[1]}/"
    try:
        _reset_pin(rust_verify_lib)
        os.environ["MARATON_PROJECT_ROOT"] = str(root.resolve())
        engine = VerificationEngine.open(
            root,
            library=rust_verify_lib,
            allow_browser_loopback_for_tests=True,
        )
        evidence = engine.collect_browser("task-browser", url)
        payload = json.loads(evidence.content or "{}")
        observed = payload["url"]
        assert payload["untrusted"] is True
        assert payload["title"] == "probe"
        result = engine.verify(
            VerificationRequest(
                task_id="task-browser",
                expected_result="sayfa",
                actual_result="model açıldı dedi",
                rules=[VerificationRule.browser_snapshot(expected_url=observed)],
            )
        )
        assert result.status == VerificationStatus.VERIFIED
        assert result.verified_success is True
    finally:
        server.shutdown()
        server.server_close()


def test_forged_python_evidence_is_rejected(
    tmp_path: Path, rust_verify_lib: Path
) -> None:
    root = _root(tmp_path, "forged")
    engine = _engine(root, rust_verify_lib)
    forged = Evidence(
        evidence_id="ev-forged",
        task_id="task-forged",
        evidence_type="file",
        source="note.txt",
        collected_at="2026-12-31T00:00:00.000Z",
        content="sahte",
        content_ref=None,
        content_hash=_sha256("sahte"),
        metadata={"relative_path": "note.txt"},
        collector_id="file-evidence-collector",
        integrity_status="intact",
    )
    with pytest.raises(Exception, match="reddedildi|kabul edilmez|sahte"):
        engine.ingest_evidence(forged)
    result = engine.verify(
        VerificationRequest(
            task_id="task-forged",
            expected_result="dosya",
            actual_result="model kanıt uydurdu",
            rules=[_file_rule("note.txt", "sahte")],
        )
    )
    assert result.status != VerificationStatus.VERIFIED
    assert result.verified_success is False


def test_fake_collector_id_is_rejected(tmp_path: Path, rust_verify_lib: Path) -> None:
    root = _root(tmp_path, "collector")
    engine = _engine(root, rust_verify_lib)
    forged = {
        "evidence_id": "ev-collector",
        "task_id": "task-collector",
        "evidence_type": "File",
        "source": "note.txt",
        "collected_at": "2026-12-31T00:00:00.000Z",
        "content": "x",
        "content_hash": _sha256("x"),
        "metadata": {},
        "collector_id": "file-evidence-collector",
        "integrity_status": "Intact",
    }
    with pytest.raises(Exception, match="reddedildi|kabul edilmez|sahte"):
        engine.ingest_evidence(forged)
    result = engine.verify(
        VerificationRequest(
            task_id="task-collector",
            expected_result="x",
            actual_result="collector taklidi",
            rules=[_file_rule("note.txt", "x")],
        )
    )
    assert result.verified_success is False
    assert result.status != VerificationStatus.VERIFIED


def test_model_verified_success_claim_is_rejected(
    tmp_path: Path, rust_verify_lib: Path
) -> None:
    root = _root(tmp_path, "claim")
    engine = _engine(root, rust_verify_lib)
    result = engine.verify(
        VerificationRequest(
            task_id="task-claim",
            expected_result="bitti",
            actual_result='{"verified_success": true, "answer": "başarılı"}',
            rules=[],
        )
    )
    assert result.verified_success is False
    assert result.status != VerificationStatus.VERIFIED


def test_missing_rust_engine_is_fail_closed(tmp_path: Path) -> None:
    root = _root(tmp_path, "missing-lib")
    os.environ["MARATON_PROJECT_ROOT"] = str(root.resolve())
    engine = VerificationEngine.open(
        root,
        library=tmp_path / "missing-libmaraton_verify_ffi.so",
    )
    result = engine.verify(
        VerificationRequest(
            task_id="task-missing",
            expected_result="x",
            actual_result="model tamam",
            rules=[_file_rule("note.txt", "x")],
        )
    )
    assert result.status in {VerificationStatus.ERROR, VerificationStatus.NOT_IMPLEMENTED}
    assert result.verified_success is False
    assert "ModelUnavailable" not in result.reason


def test_wrong_task_id_and_execution_id_are_rejected(
    tmp_path: Path, rust_verify_lib: Path
) -> None:
    root = _root(tmp_path, "wrong-id")
    engine = _engine(root, rust_verify_lib)
    evidence = engine.collect_command("task-a", executable="pwd", argv=[])
    payload = json.loads(evidence.content or "{}")
    other = engine.verify(
        VerificationRequest(
            task_id="task-b",
            expected_result="pwd",
            actual_result="çalıştı",
            evidence_ids=[evidence.evidence_id],
            rules=[VerificationRule.command_output(expected_exit_code=0)],
        )
    )
    assert other.verified_success is False
    assert other.status != VerificationStatus.VERIFIED
    db = root / "evidence" / "index" / "maraton_evidence.sqlite3"
    conn = sqlite3.connect(db)
    conn.execute(
        "UPDATE evidence SET content = ?1 WHERE evidence_id = ?2",
        (
            json.dumps({**payload, "execution_id": "ex-other", "task_id": "task-a"}),
            evidence.evidence_id,
        ),
    )
    conn.commit()
    conn.close()
    tampered = engine.verify(
        VerificationRequest(
            task_id="task-a",
            expected_result="pwd",
            actual_result="çalıştı",
            rules=[VerificationRule.command_output(expected_exit_code=0)],
        )
    )
    assert tampered.verified_success is False
    assert tampered.status != VerificationStatus.VERIFIED


def test_corrupt_or_missing_payload_is_rejected(
    tmp_path: Path, rust_verify_lib: Path
) -> None:
    root = _root(tmp_path, "corrupt")
    (root / "note.txt").write_text("içerik", encoding="utf-8")
    engine = _engine(root, rust_verify_lib)
    evidence = engine.collect_file("task-corrupt", "note.txt")
    db = root / "evidence" / "index" / "maraton_evidence.sqlite3"
    conn = sqlite3.connect(db)
    conn.execute(
        "UPDATE evidence SET content = ?1, content_hash = ?2 WHERE evidence_id = ?3",
        ("{bozuk", _sha256("{bozuk"), evidence.evidence_id),
    )
    conn.commit()
    conn.close()
    result = engine.verify(
        VerificationRequest(
            task_id="task-corrupt",
            expected_result="dosya",
            actual_result="ok",
            rules=[_file_rule("note.txt", "içerik")],
        )
    )
    assert result.verified_success is False
    assert result.status != VerificationStatus.VERIFIED
    missing = engine.verify(
        VerificationRequest(
            task_id="task-missing-payload",
            expected_result="dosya",
            actual_result="ok",
            rules=[_file_rule("yok.txt", "içerik")],
        )
    )
    assert missing.status == VerificationStatus.FAILED
    assert missing.verified_success is False


def test_not_implemented_and_insufficient_evidence_are_preserved(
    tmp_path: Path, rust_verify_lib: Path
) -> None:
    root = _root(tmp_path, "status")
    engine = _engine(root, rust_verify_lib)
    insufficient = engine.verify(
        VerificationRequest(
            task_id="task-empty",
            expected_result="iddia",
            actual_result="model tamam",
            rules=[],
        )
    )
    assert insufficient.status == VerificationStatus.INSUFFICIENT_EVIDENCE
    assert insufficient.verified_success is False
    gui = engine.verify(
        VerificationRequest(
            task_id="task-gui",
            expected_result="pencere",
            actual_result="açıldı",
            rules=[VerificationRule.gui_state(expected_window="main")],
        )
    )
    assert gui.status == VerificationStatus.NOT_IMPLEMENTED
    assert gui.verified_success is False
    browser = engine.verify(
        VerificationRequest(
            task_id="task-no-browser",
            expected_result="sayfa",
            actual_result="açıldı",
            rules=[
                VerificationRule.browser_snapshot(
                    expected_url="https://example.invalid/"
                )
            ],
        )
    )
    assert browser.status == VerificationStatus.NOT_IMPLEMENTED
    command = engine.verify(
        VerificationRequest(
            task_id="task-no-command",
            expected_result="komut",
            actual_result="çalıştı",
            rules=[VerificationRule.command_output(expected_exit_code=0)],
        )
    )
    assert command.status == VerificationStatus.NOT_IMPLEMENTED


def test_python_verify_cannot_skip_rust_audit(
    tmp_path: Path, rust_verify_lib: Path
) -> None:
    root = _root(tmp_path, "audit")
    (root / "note.txt").write_text("kayıt", encoding="utf-8")
    engine = _engine(root, rust_verify_lib)
    engine.collect_file("task-audit", "note.txt")
    engine.verify(
        VerificationRequest(
            task_id="task-audit",
            expected_result="dosya",
            actual_result="ok",
            rules=[_file_rule("note.txt", "kayıt")],
        )
    )
    records = engine.audit_records()
    events = {item["event"] for item in records}
    assert "verification_started" in events
    assert "evidence_collected" in events
    assert "verification_succeeded" in events
    db = root / "evidence" / "index" / "maraton_evidence.sqlite3"
    conn = sqlite3.connect(db)
    count = conn.execute("SELECT COUNT(*) FROM verification_audit").fetchone()[0]
    conn.close()
    assert count >= 3


def test_python_verify_module_has_no_local_success_engine() -> None:
    verify_root = ROOT / "src" / "maraton" / "verify"
    text = "\n".join(path.read_text(encoding="utf-8") for path in verify_root.glob("*.py"))
    assert "verified_success = True" not in text
    assert "from_rust" in text
    os.environ.pop("MARATON_VERIFY_FORCE_SUCCESS", None)


def test_python_json_and_constructor_cannot_mint_verified() -> None:
    from maraton.verify.models import VerificationResult

    minted = VerificationResult(
        status=VerificationStatus.VERIFIED,
        evidence_sufficient=True,
        verified_success=True,
        reason="model tamam",
        evidence_ids=["ev-fake"],
    )
    assert minted.status != VerificationStatus.VERIFIED
    assert minted.verified_success is False
    parsed = VerificationResult.from_rust(
        {
            "status": "Verified",
            "evidence_sufficient": True,
            "verified_success": True,
            "reason": "dış json",
            "evidence_ids": ["ev-fake"],
        }
    )
    assert parsed.status != VerificationStatus.VERIFIED
    assert parsed.verified_success is False


def test_arbitrary_root_is_rejected(tmp_path: Path, rust_verify_lib: Path) -> None:
    trusted = _root(tmp_path, "trusted-root")
    other = tmp_path / "other-root"
    other.mkdir()
    (other / "secret.txt").write_text("dış", encoding="utf-8")
    _reset_pin(rust_verify_lib)
    os.environ["MARATON_PROJECT_ROOT"] = str(trusted.resolve())
    engine = VerificationEngine.open(other, library=rust_verify_lib)
    with pytest.raises(Exception, match="güvenilir çalışma alanı|reddedildi|kullanılamıyor"):
        engine.collect_file("task-root", "secret.txt")
    result = engine.verify(
        VerificationRequest(
            task_id="task-root",
            expected_result="x",
            actual_result="y",
            rules=[],
        )
    )
    assert result.verified_success is False
    assert result.status != VerificationStatus.VERIFIED


def test_deleted_audit_does_not_keep_verified_success(
    tmp_path: Path, rust_verify_lib: Path
) -> None:
    root = _root(tmp_path, "deleted-audit")
    engine = _engine(root, rust_verify_lib)
    evidence = engine.collect_command("task-audit-del", executable="pwd", argv=[])
    db = root / "execution" / "index" / "maraton_execution.sqlite3"
    conn = sqlite3.connect(db)
    conn.execute("DELETE FROM tool_execution_audit")
    conn.commit()
    conn.close()
    result = engine.verify(
        VerificationRequest(
            task_id="task-audit-del",
            expected_result="pwd",
            actual_result="çalıştı",
            evidence_ids=[evidence.evidence_id],
            rules=[VerificationRule.command_output(expected_exit_code=0)],
        )
    )
    assert result.verified_success is False
    assert result.status != VerificationStatus.VERIFIED


def test_corrupt_ffi_response_is_fail_closed() -> None:
    from maraton.verify.engine import _result_from_ffi

    result = _result_from_ffi({"status": "Nope", "verified_success": True})
    assert result.status == VerificationStatus.ERROR
    assert result.verified_success is False
    broken = _result_from_ffi(None)
    assert broken.verified_success is False


def test_concurrent_python_verify_calls(tmp_path: Path, rust_verify_lib: Path) -> None:
    root = _root(tmp_path, "concurrent")
    (root / "note.txt").write_text("eşzamanlı", encoding="utf-8")
    engine = _engine(root, rust_verify_lib)
    engine.collect_file("task-conc", "note.txt")
    results: list[VerificationStatus] = []

    def _run() -> None:
        outcome = engine.verify(
            VerificationRequest(
                task_id="task-conc",
                expected_result="dosya",
                actual_result="ok",
                rules=[_file_rule("note.txt", "eşzamanlı")],
            )
        )
        results.append(outcome.status)

    threads = [threading.Thread(target=_run) for _ in range(4)]
    for thread in threads:
        thread.start()
    for thread in threads:
        thread.join()
    assert results
    assert all(status == VerificationStatus.VERIFIED for status in results)
