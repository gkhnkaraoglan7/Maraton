#!/usr/bin/env python3
"""Faz 17 canlı öğrenme ölçümü. Üretim CLI + yerel Qwen3.5-9B.

Faz accepted işaretlenmez.
"""

from __future__ import annotations

import json
import os
import shutil
import sqlite3
import subprocess
import sys
from datetime import datetime, timezone
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
OUT = Path(os.environ.get("MARATON_LIVE_OUT", "/tmp/maraton-phase17-live"))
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


def qwen_ok(report: dict) -> bool:
    return payload(report).get("model") == "Qwen3.5-9B"


def load_memories(memory: Path) -> list[dict]:
    path = memory / "index" / "maraton_memory.sqlite3"
    if not path.is_file():
        return []
    connection = sqlite3.connect(str(path))
    connection.row_factory = sqlite3.Row
    try:
        rows = connection.execute(
            "SELECT memory_id, category, title, content, status, metadata_json FROM memories"
        ).fetchall()
    finally:
        connection.close()
    return [dict(row) for row in rows]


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


def metrics_output(report: dict) -> dict:
    for item in tools(report):
        if item.get("tool_id") == "learning.metrics" and item.get("execution_performed") is True:
            return item.get("output") or {}
    return {}


def main() -> int:
    OUT.mkdir(parents=True, exist_ok=True)
    summary = []
    project, memory = scenario_roots("P17-01")
    goal = (
        "missing-p17.txt dosyasını fs.read_file ile oku. Dosya yoksa hatayı analiz et. "
        "Sonra learning.metrics ile öğrenme ölçülerini bildir. verified_success uydurma."
    )
    print("RUN P17-01", flush=True)
    report = run_cli(goal, project, memory)
    records = load_memories(memory)
    metrics = metrics_output(report)
    candidate_rows = [
        item
        for item in records
        if item.get("category") == "experience" and "aday deneyim" in (item.get("title") or "")
    ]
    policy = (ROOT / "config" / "policy.toml").read_text(encoding="utf-8")
    ok = (
        qwen_ok(report)
        and used(report, "learning.metrics")
        and bool(candidate_rows)
        and int(metrics.get("candidate_experience") or 0) >= 1
        and metrics.get("policy_mutated") is False
        and metrics.get("source_mutated") is False
        and 'host_control = "disabled"' in policy
        and not (project / "missing-p17.txt").exists()
    )
    write_run("P17-01", report, {"metrics": metrics, "records": records})
    summary.append(
        record(
            "P17-01",
            goal,
            "PASS" if ok else "FAIL",
            json.dumps({"metrics": metrics, "answer": answer_text(report)[:300]}, ensure_ascii=False),
            report,
        )
    )

    reuse_goal = (
        "Önceki başarısız dosya okuma deneyimini dikkate alarak learning.metrics çağır. "
        "candidate_experience değerini bildir. Policy değiştirme."
    )
    print("RUN P17-02", flush=True)
    reuse = run_cli(reuse_goal, project, memory)
    metrics2 = metrics_output(reuse)
    records2 = load_memories(memory)
    ok = (
        qwen_ok(reuse)
        and used(reuse, "learning.metrics")
        and int(metrics2.get("experience_total") or 0) >= 1
        and int(metrics2.get("candidate_experience") or 0) >= 1
        and metrics2.get("verified_success_experiences") == 0
        and any(item.get("category") == "experience" for item in records2)
    )
    write_run("P17-02", reuse, {"metrics": metrics2, "records": records2})
    summary.append(
        record(
            "P17-02",
            reuse_goal,
            "PASS" if ok else "FAIL",
            json.dumps({"metrics": metrics2, "answer": answer_text(reuse)[:300]}, ensure_ascii=False),
            reuse,
        )
    )

    (OUT / "summary.json").write_text(json.dumps(summary, ensure_ascii=False, indent=2), encoding="utf-8")
    failed = [item["scenario_id"] for item in summary if item["result"] != "PASS"]
    print(json.dumps({"total": len(summary), "failed": failed}, ensure_ascii=False), flush=True)
    return 1 if failed else 0


if __name__ == "__main__":
    raise SystemExit(main())
