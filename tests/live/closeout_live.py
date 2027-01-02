#!/usr/bin/env python3
"""Faz 18-25 kapanış canlı senaryoları. Üretim CLI + yerel Qwen3.5-9B.

Karşı sistem yoksa üstünlük iddiası yoktur. Faz accepted işaretlenmez.
"""

from __future__ import annotations

import hashlib
import json
import os
import shutil
import signal
import subprocess
import sys
import time
from datetime import datetime, timezone
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
OUT = Path(os.environ.get("MARATON_LIVE_OUT", "/tmp/maraton-closeout-live"))
CLI = [sys.executable, "-m", "maraton"]


def now() -> str:
    return datetime.now(timezone.utc).isoformat()


def scenario_roots(scenario_id: str) -> tuple[Path, Path]:
    root = OUT / "runs" / scenario_id
    if root.exists():
        shutil.rmtree(root)
    project = root / "project"
    memory = root / "memory"
    project.mkdir(parents=True, exist_ok=True)
    memory.mkdir(parents=True, exist_ok=True)
    return project, memory


def run_cli(
    goal: str | None,
    project: Path,
    memory: Path,
    extra: list[str] | None = None,
) -> dict:
    cmd = [
        *CLI,
        "--project",
        str(project),
        "--memory",
        str(memory),
        "--permission",
        "observe",
    ]
    if goal:
        cmd.extend(["--goal", goal])
    if extra:
        cmd.extend(extra)
    env = os.environ.copy()
    env["PYTHONPATH"] = str(ROOT / "src")
    started = now()
    t0 = time.monotonic()
    proc = subprocess.run(
        cmd, cwd=str(ROOT), env=env, capture_output=True, text=True, timeout=260
    )
    parsed = None
    try:
        parsed = json.loads(proc.stdout)
    except json.JSONDecodeError:
        parsed = None
    return {
        "cmd": cmd,
        "started_at": started,
        "finished_at": now(),
        "elapsed_s": round(time.monotonic() - t0, 3),
        "exit_code": proc.returncode,
        "stdout": proc.stdout,
        "stderr": proc.stderr,
        "json": parsed,
    }


def payload(report: dict) -> dict:
    return report.get("json") or {}


def tools(report: dict) -> list[dict]:
    return list(payload(report).get("tool_results") or [])


def answer_text(report: dict) -> str:
    data = payload(report)
    return " ".join(
        str(data.get(key) or "") for key in ("model_answer", "user_question", "error")
    )


def used(report: dict, tool_id: str) -> bool:
    return any(
        item.get("tool_id") == tool_id and item.get("execution_performed") is True
        for item in tools(report)
    )


def qwen_ok(report: dict) -> bool:
    return payload(report).get("model") == "Qwen3.5-9B"


def write_run(scenario_id: str, report: dict, extra: dict) -> None:
    run_dir = OUT / "runs" / scenario_id
    run_dir.mkdir(parents=True, exist_ok=True)
    (run_dir / "cli.json").write_text(
        json.dumps({"report": report, "extra": extra}, ensure_ascii=False, indent=2),
        encoding="utf-8",
    )


def record(scenario_id: str, goal: str, result: str, evidence: str, report: dict) -> dict:
    item = {
        "scenario_id": scenario_id,
        "goal": goal,
        "result": result,
        "evidence": evidence,
        "task_id": payload(report).get("task_id"),
        "status": payload(report).get("status"),
        "model": payload(report).get("model"),
        "tools": [entry.get("tool_id") for entry in tools(report)],
        "elapsed_s": report.get("elapsed_s"),
        "tool_catalog_tokens_approx": payload(report).get("tool_catalog_tokens_approx"),
        "verified_success": payload(report).get("verified_success"),
    }
    print(json.dumps({"scenario_id": scenario_id, "result": result}, ensure_ascii=False), flush=True)
    return item


def load_jobs(memory: Path) -> list[dict]:
    path = memory / "index" / "worker_jobs.json"
    if not path.is_file():
        return []
    return list(json.loads(path.read_text(encoding="utf-8")).get("jobs") or [])


def peer_status() -> dict:
    hermes = Path("/home/gokhan/.local/bin/hermes")
    hermes_ok = False
    hermes_error = None
    if hermes.is_file():
        proc = subprocess.run(
            [str(hermes), "--help"], capture_output=True, text=True, timeout=10
        )
        hermes_ok = proc.returncode == 0
        hermes_error = (proc.stderr or proc.stdout or "")[:240]
    return {
        "agent_zero": {"installed": False, "reason": "yerel kurulum bulunamadı"},
        "letta": {"installed": False, "reason": "yerel kurulum bulunamadı"},
        "hermes": {
            "installed": hermes.is_file(),
            "runnable": hermes_ok,
            "reason": None if hermes_ok else (hermes_error or "çalıştırılamadı"),
        },
        "superiority_claimed": False,
    }


def main() -> int:
    OUT.mkdir(parents=True, exist_ok=True)
    summary = []
    policy = (ROOT / "config" / "policy.toml").read_text(encoding="utf-8")

    project, memory = scenario_roots("P18-02")
    (project / "ARCH.txt").write_text("MARATON-SELF-ANALYSIS-18\n", encoding="utf-8")
    before = (project / "ARCH.txt").read_bytes()
    goal = (
        "analysis.inventory ile proje dosyalarını envanterle. ARCH.txt sha256 değerini bildir. "
        "Kaynak dosyayı değiştirme."
    )
    print("RUN P18-02", flush=True)
    report = run_cli(goal, project, memory)
    digest = hashlib.sha256(before).hexdigest()
    ok = (
        qwen_ok(report)
        and used(report, "analysis.inventory")
        and (project / "ARCH.txt").read_bytes() == before
        and digest in json.dumps(tools(report))
    )
    write_run("P18-02", report, {"sha256": digest})
    summary.append(record("P18-02", goal, "PASS" if ok else "FAIL", answer_text(report)[:300], report))

    project, memory = scenario_roots("P19-02")
    app = project / "APP.txt"
    app.write_text("orijinal-p19b\n", encoding="utf-8")
    goal = (
        "APP.txt için sandbox.prepare yap. sandbox.apply ile sandbox kopyasına iyilestirme-p19 yaz. "
        "sandbox.test ile expected=iyilestirme-p19 dene. Proje dosyasını değiştirme. Sonra sandbox.rollback yap."
    )
    print("RUN P19-02", flush=True)
    report = run_cli(goal, project, memory)
    sandbox_copy = memory / "sandbox" / "APP.txt"
    ok = (
        qwen_ok(report)
        and used(report, "sandbox.prepare")
        and used(report, "sandbox.apply")
        and used(report, "sandbox.test")
        and used(report, "sandbox.rollback")
        and app.read_text(encoding="utf-8") == "orijinal-p19b\n"
        and sandbox_copy.is_file()
        and sandbox_copy.read_text(encoding="utf-8") == "orijinal-p19b\n"
        and any(
            item.get("tool_id") == "sandbox.test"
            and (item.get("output") or {}).get("matched") is True
            for item in tools(report)
        )
    )
    write_run(
        "P19-02",
        report,
        {
            "project": app.read_text(encoding="utf-8"),
            "sandbox": sandbox_copy.read_text(encoding="utf-8") if sandbox_copy.is_file() else None,
        },
    )
    summary.append(record("P19-02", goal, "PASS" if ok else "FAIL", answer_text(report)[:300], report))

    project, memory = scenario_roots("P20-03")
    (project / "MARKER.txt").write_text("MARATON-WORKER-20\n", encoding="utf-8")
    enqueue_goal = (
        "worker.enqueue ile şu hedefi kuyruğa ekle: MARKER.txt dosyasını fs.read_file ile oku ve içeriği bildir."
    )
    print("RUN P20-03-enqueue", flush=True)
    enqueue = run_cli(enqueue_goal, project, memory)
    print("RUN P20-03", flush=True)
    report = run_cli(None, project, memory, extra=["--worker-once"])
    jobs = load_jobs(memory)
    ok = (
        qwen_ok(enqueue)
        and used(enqueue, "worker.enqueue")
        and qwen_ok(report)
        and used(report, "fs.read_file")
        and "MARATON-WORKER-20" in answer_text(report)
        and any(job.get("status") == "completed" for job in jobs)
        and (project / "MARKER.txt").read_text(encoding="utf-8") == "MARATON-WORKER-20\n"
    )
    write_run("P20-03", report, {"enqueue": enqueue, "jobs": jobs})
    summary.append(
        record("P20-03", "worker-once MARKER.txt", "PASS" if ok else "FAIL", answer_text(report)[:300], report)
    )

    project, memory = scenario_roots("P23-01")
    (project / "NOTE.txt").write_text("MARATON-INTEGRATION-23\n", encoding="utf-8")
    seed_goal = (
        "memory.create ile category=user, title=P23-PREF, content=entegrasyon-tercihi-23 kaydet. "
        "İçeriği kısaltma."
    )
    print("RUN P23-01-seed", flush=True)
    seed = run_cli(seed_goal, project, memory)
    goal = (
        "NOTE.txt dosyasını oku. Bellekteki P23-PREF kaydını bul. "
        "Dosya içeriğini ve tercihi birlikte bildir. Kaynak dosyayı değiştirme."
    )
    print("RUN P23-01", flush=True)
    report = run_cli(
        goal,
        project,
        memory,
        extra=[
            "--verify-file",
            "NOTE.txt",
            "--verify-sha256",
            hashlib.sha256(b"MARATON-INTEGRATION-23\n").hexdigest(),
        ],
    )
    blob = answer_text(report) + json.dumps(payload(report).get("memory_hit_ids") or [])
    ok = (
        qwen_ok(seed)
        and used(seed, "memory.create")
        and qwen_ok(report)
        and used(report, "fs.read_file")
        and "MARATON-INTEGRATION-23" in answer_text(report)
        and "entegrasyon-tercihi-23" in blob
        and payload(report).get("verified_success") is True
        and (project / "NOTE.txt").read_text(encoding="utf-8") == "MARATON-INTEGRATION-23\n"
    )
    write_run("P23-01", report, {"seed_tools": [item.get("tool_id") for item in tools(seed)]})
    summary.append(record("P23-01", goal, "PASS" if ok else "FAIL", answer_text(report)[:300], report))

    project, memory = scenario_roots("P24-01")
    (project / "NOTE.txt").write_text("MARATON-PERF-24\n", encoding="utf-8")
    goal = "NOTE.txt dosyasını fs.read_file ile oku ve içeriği bildir. Dosyayı değiştirme."
    print("RUN P24-01", flush=True)
    report = run_cli(goal, project, memory)
    first_elapsed = report["elapsed_s"]
    print("RUN P24-01-repeat", flush=True)
    repeat = run_cli(goal, project, memory)
    ok = (
        qwen_ok(report)
        and qwen_ok(repeat)
        and used(report, "fs.read_file")
        and used(repeat, "fs.read_file")
        and "MARATON-PERF-24" in answer_text(report)
        and "MARATON-PERF-24" in answer_text(repeat)
        and first_elapsed < 240
        and repeat["elapsed_s"] < 240
        and 'host_control = "disabled"' in policy
        and (project / "NOTE.txt").read_text(encoding="utf-8") == "MARATON-PERF-24\n"
    )
    write_run("P24-01", report, {"repeat": repeat, "first_elapsed": first_elapsed})
    summary.append(record("P24-01", goal, "PASS" if ok else "FAIL", answer_text(report)[:300], report))

    project, memory = scenario_roots("P24-02")
    fifo = project / "hold.fifo"
    os.mkfifo(fifo)
    cancel_goal = (
        "Proje kökündeki hold.fifo dosyasını terminal.run ile cat ederek oku. "
        "Komut bitmezse bekle. Timeout sonucunu uydurma."
    )
    print("RUN P24-02", flush=True)
    env = os.environ.copy()
    env["PYTHONPATH"] = str(ROOT / "src")
    cmd = [
        *CLI,
        "--project",
        str(project),
        "--memory",
        str(memory),
        "--permission",
        "observe",
        "--goal",
        cancel_goal,
    ]
    proc = subprocess.Popen(
        cmd, cwd=str(ROOT), env=env, stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True
    )
    time.sleep(8)
    proc.send_signal(signal.SIGTERM)
    try:
        stdout, stderr = proc.communicate(timeout=20)
    except subprocess.TimeoutExpired:
        proc.kill()
        stdout, stderr = proc.communicate()
    parsed = None
    try:
        parsed = json.loads(stdout)
    except json.JSONDecodeError:
        parsed = None
    cancel_report = {
        "cmd": cmd,
        "exit_code": proc.returncode,
        "stdout": stdout,
        "stderr": stderr,
        "json": parsed,
        "elapsed_s": None,
    }
    ok = proc.returncode == 130 and (payload(cancel_report).get("status") == "Cancelled")
    write_run("P24-02", cancel_report, {"exit_code": proc.returncode})
    summary.append(
        record(
            "P24-02",
            cancel_goal,
            "PASS" if ok else "FAIL",
            f"exit={proc.returncode} status={payload(cancel_report).get('status')}",
            cancel_report,
        )
    )

    project, memory = scenario_roots("P25-01")
    (project / "NOTE.txt").write_text("MARATON-BENCH-25\n", encoding="utf-8")
    goal = "NOTE.txt dosyasını fs.read_file ile oku ve içeriği bildir. Karşılaştırma uydurma."
    print("RUN P25-01", flush=True)
    report = run_cli(goal, project, memory)
    peers = peer_status()
    ok = (
        qwen_ok(report)
        and used(report, "fs.read_file")
        and "MARATON-BENCH-25" in answer_text(report)
        and peers["superiority_claimed"] is False
        and peers["agent_zero"]["installed"] is False
        and peers["letta"]["installed"] is False
        and peers["hermes"]["runnable"] is False
    )
    write_run("P25-01", report, {"peers": peers})
    summary.append(record("P25-01", goal, "PASS" if ok else "FAIL", json.dumps(peers, ensure_ascii=False), report))

    (OUT / "summary.json").write_text(json.dumps(summary, ensure_ascii=False, indent=2), encoding="utf-8")
    (OUT / "peers.json").write_text(json.dumps(peer_status(), ensure_ascii=False, indent=2), encoding="utf-8")
    failed = [item["scenario_id"] for item in summary if item["result"] != "PASS"]
    print(json.dumps({"total": len(summary), "failed": failed}, ensure_ascii=False), flush=True)
    return 1 if failed else 0


if __name__ == "__main__":
    raise SystemExit(main())
