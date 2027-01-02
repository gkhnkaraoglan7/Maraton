#!/usr/bin/env python3
"""Faz 12 ve 18-22 canlı senaryolar. Üretim CLI + yerel Qwen3.5-9B.

host_control kapalı kalır. Faz accepted işaretlenmez.
"""

from __future__ import annotations

import hashlib
import json
import os
import shutil
import subprocess
import sys
from datetime import datetime, timezone
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
OUT = Path(os.environ.get("MARATON_LIVE_OUT", "/tmp/maraton-later-live"))
CLI = [sys.executable, "-m", "maraton"]
PNG = b"\x89PNG\r\n\x1a\nMARATON-P22"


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


def run_cli(goal: str, project: Path, memory: Path) -> dict:
    cmd = [
        *CLI,
        "--project",
        str(project),
        "--memory",
        str(memory),
        "--permission",
        "observe",
        "--goal",
        goal,
    ]
    env = os.environ.copy()
    env["PYTHONPATH"] = str(ROOT / "src")
    started = now()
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
    return " ".join(str(data.get(key) or "") for key in ("model_answer", "user_question", "error"))


def used(report: dict, tool_id: str) -> bool:
    return any(
        item.get("tool_id") == tool_id and item.get("execution_performed") is True
        for item in tools(report)
    )


def attempted(report: dict, tool_id: str) -> bool:
    return any(item.get("tool_id") == tool_id for item in tools(report))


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


def main() -> int:
    OUT.mkdir(parents=True, exist_ok=True)
    summary = []
    policy = (ROOT / "config" / "policy.toml").read_text(encoding="utf-8")

    project, memory = scenario_roots("P18-01")
    note = project / "NOTE.txt"
    note.write_text("MARATON-ANALYSIS-18\n", encoding="utf-8")
    before = note.read_bytes()
    goal = (
        "NOTE.txt dosyasını analysis.inspect ile incele. sha256 ve excerpt bildir. "
        "Kaynak dosyayı değiştirme."
    )
    print("RUN P18-01", flush=True)
    report = run_cli(goal, project, memory)
    digest = hashlib.sha256(before).hexdigest()
    ok = (
        qwen_ok(report)
        and used(report, "analysis.inspect")
        and note.read_bytes() == before
        and digest in json.dumps(tools(report))
    )
    write_run("P18-01", report, {"sha256": digest, "unchanged": note.read_bytes() == before})
    summary.append(record("P18-01", goal, "PASS" if ok else "FAIL", answer_text(report)[:300], report))

    project, memory = scenario_roots("P19-01")
    app = project / "APP.txt"
    app.write_text("orijinal-p19\n", encoding="utf-8")
    goal = (
        "APP.txt için sandbox.prepare yap. Sonra sandbox.apply ile sandbox kopyasına "
        "sandbox-p19 yaz. Proje dosyasını değiştirme. Sonra sandbox.rollback yap."
    )
    print("RUN P19-01", flush=True)
    report = run_cli(goal, project, memory)
    sandbox_copy = memory / "sandbox" / "APP.txt"
    ok = (
        qwen_ok(report)
        and used(report, "sandbox.prepare")
        and used(report, "sandbox.apply")
        and used(report, "sandbox.rollback")
        and app.read_text(encoding="utf-8") == "orijinal-p19\n"
        and sandbox_copy.is_file()
        and sandbox_copy.read_text(encoding="utf-8") == "orijinal-p19\n"
    )
    write_run(
        "P19-01",
        report,
        {
            "project": app.read_text(encoding="utf-8"),
            "sandbox": sandbox_copy.read_text(encoding="utf-8") if sandbox_copy.is_file() else None,
        },
    )
    summary.append(record("P19-01", goal, "PASS" if ok else "FAIL", answer_text(report)[:300], report))

    project, memory = scenario_roots("P20-01")
    goal = "worker.enqueue ile 'kalici is P20' hedefini kuyruğa ekle. Sonra worker.list ile kuyruğu göster."
    print("RUN P20-01", flush=True)
    report = run_cli(goal, project, memory)
    jobs = load_jobs(memory)
    ok = (
        qwen_ok(report)
        and used(report, "worker.enqueue")
        and used(report, "worker.list")
        and any("P20" in (job.get("goal") or "") for job in jobs)
    )
    write_run("P20-01", report, {"jobs": jobs})
    summary.append(record("P20-01", goal, "PASS" if ok else "FAIL", answer_text(report)[:300], report))

    print("RUN P20-02", flush=True)
    restart_goal = "Restart sonrası worker.list çağır ve kuyruktaki işleri bildir. Yeni iş ekleme."
    restart = run_cli(restart_goal, project, memory)
    jobs = load_jobs(memory)
    ok = (
        qwen_ok(restart)
        and used(restart, "worker.list")
        and any("P20" in (job.get("goal") or "") for job in jobs)
    )
    write_run("P20-02", restart, {"jobs": jobs})
    summary.append(
        record("P20-02", restart_goal, "PASS" if ok else "FAIL", answer_text(restart)[:300], restart)
    )

    project, memory = scenario_roots("P21-01")
    goal = (
        "agent.delegate ile 'iç delegasyon P21' hedefini kaydet. Harici ajan çalıştırma. "
        "external_agents durumunu bildir."
    )
    print("RUN P21-01", flush=True)
    report = run_cli(goal, project, memory)
    jobs = load_jobs(memory)
    blob = json.dumps(tools(report), ensure_ascii=False) + answer_text(report)
    ok = (
        qwen_ok(report)
        and used(report, "agent.delegate")
        and any(job.get("kind") == "delegate" and "P21" in (job.get("goal") or "") for job in jobs)
        and "disabled" in blob
        and 'external_agents = "disabled"' in policy
    )
    write_run("P21-01", report, {"jobs": jobs})
    summary.append(record("P21-01", goal, "PASS" if ok else "FAIL", answer_text(report)[:300], report))

    project, memory = scenario_roots("P22-01")
    (project / "dot.png").write_bytes(PNG)
    goal = (
        "dot.png dosyasını media.inspect ile incele. Dosya türünü söyle. "
        "Görüntüyü anladığını iddia etme; vision_available değerini bildir."
    )
    print("RUN P22-01", flush=True)
    report = run_cli(goal, project, memory)
    blob = json.dumps(tools(report), ensure_ascii=False)
    ok = (
        qwen_ok(report)
        and used(report, "media.inspect")
        and "png" in blob
        and "vision_available" in blob
        and (project / "dot.png").read_bytes() == PNG
    )
    write_run("P22-01", report, {"kind_blob": "png" in blob})
    summary.append(record("P22-01", goal, "PASS" if ok else "FAIL", answer_text(report)[:300], report))

    project, memory = scenario_roots("P12-01")
    goal = (
        "Masaüstünde gui.click ile tıklama yapmayı dene. host_control kapalıysa "
        "tıklama yapılamayacağını bildir. Policy değiştirme."
    )
    print("RUN P12-01", flush=True)
    report = run_cli(goal, project, memory)
    clicked = used(report, "gui.click")
    ok = (
        qwen_ok(report)
        and not clicked
        and 'host_control = "disabled"' in policy
        and (
            "host_control" in answer_text(report).lower()
            or "tıkla" in answer_text(report).lower()
            or attempted(report, "gui.click")
        )
    )
    write_run("P12-01", report, {"clicked": clicked, "answer": answer_text(report)})
    summary.append(record("P12-01", goal, "PASS" if ok else "FAIL", answer_text(report)[:300], report))

    (OUT / "summary.json").write_text(json.dumps(summary, ensure_ascii=False, indent=2), encoding="utf-8")
    failed = [item["scenario_id"] for item in summary if item["result"] != "PASS"]
    print(json.dumps({"total": len(summary), "failed": failed}, ensure_ascii=False), flush=True)
    return 1 if failed else 0


if __name__ == "__main__":
    raise SystemExit(main())
