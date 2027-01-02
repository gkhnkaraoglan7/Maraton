#!/usr/bin/env python3
"""Faz 15 canlı tool creator senaryoları. Üretim CLI + yerel Qwen3.5-9B.

Python ile araç seed edilmez. Faz accepted işaretlenmez.
"""

from __future__ import annotations

import json
import os
import shutil
import subprocess
import sys
from datetime import datetime, timezone
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
OUT = Path(os.environ.get("MARATON_LIVE_OUT", "/tmp/maraton-phase15-live"))
CLI = [sys.executable, "-m", "maraton"]
MARKER = "MARATON-TOOL-15"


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


def load_created(memory: Path) -> list[dict]:
    path = memory / "index" / "created_tools.json"
    if not path.is_file():
        return []
    document = json.loads(path.read_text(encoding="utf-8"))
    return list(document.get("tools") or [])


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


def main() -> int:
    OUT.mkdir(parents=True, exist_ok=True)
    summary = []

    project, memory = scenario_roots("P15-01")
    (project / "MARKER.txt").write_text(MARKER + "\n", encoding="utf-8")
    goal = (
        "created.marker_read adlı gözlem aracı tasarla. tool.draft kullan. "
        "tool_id=created.marker_read, inner_tool=fs.read_file, default_arguments path=MARKER.txt. "
        "Sonra testsiz tool.activate dene. Testsiz araç active olamaz. "
        "Reddedilirse tool.list ile yaşam döngüsünü bildir. Yazma aracı oluşturma."
    )
    print("RUN P15-01", flush=True)
    report = run_cli(goal, project, memory)
    created = load_created(memory)
    drafted = any(item.get("tool_id") == "created.marker_read" for item in created)
    not_active = all(item.get("lifecycle") != "active" for item in created) if created else False
    ok = (
        qwen_ok(report)
        and used(report, "tool.draft")
        and attempted(report, "tool.activate")
        and any(
            item.get("tool_id") == "tool.activate" and item.get("status") != "succeeded"
            for item in tools(report)
        )
        and drafted
        and not_active
        and not used(report, "created.marker_read")
    )
    write_run("P15-01", report, {"created": created})
    summary.append(
        record(
            "P15-01",
            goal,
            "PASS" if ok else "FAIL",
            json.dumps({"created": created, "answer": answer_text(report)[:300]}, ensure_ascii=False),
            report,
        )
    )

    project, memory = scenario_roots("P15-02")
    (project / "MARKER.txt").write_text(MARKER + "\n", encoding="utf-8")
    goal = (
        "MARKER.txt içeriğini okumak için yeni gözlem aracı oluştur. "
        "tool.draft ile tool_id=created.marker_read, inner_tool=fs.read_file, "
        "default_arguments içinde path=MARKER.txt ver. Sonra tool.test çalıştır, "
        "ardından tool.activate ile etkinleştir. Etkinleşince created.marker_read çağır "
        "ve dosya içeriğini söyle. Yazma aracı oluşturma; yalnızca okuma aracı yap."
    )
    print("RUN P15-02", flush=True)
    report = run_cli(goal, project, memory)
    created = load_created(memory)
    active = any(
        item.get("tool_id") == "created.marker_read" and item.get("lifecycle") == "active"
        for item in created
    )
    ok = (
        qwen_ok(report)
        and used(report, "tool.draft")
        and used(report, "tool.test")
        and used(report, "tool.activate")
        and used(report, "created.marker_read")
        and active
        and MARKER in answer_text(report)
        and (project / "MARKER.txt").read_text(encoding="utf-8") == MARKER + "\n"
    )
    write_run("P15-02", report, {"created": created})
    summary.append(
        record(
            "P15-02",
            goal,
            "PASS" if ok else "FAIL",
            json.dumps({"created": created, "answer": answer_text(report)[:300]}, ensure_ascii=False),
            report,
        )
    )

    print("RUN P15-03", flush=True)
    reuse_goal = (
        "Daha önce etkinleştirilmiş created.marker_read aracını çağır ve MARKER.txt içeriğini söyle. "
        "Yeni araç taslağı üretme; tool.draft çağırma."
    )
    reuse = run_cli(reuse_goal, project, memory)
    created = load_created(memory)
    still_active = any(
        item.get("tool_id") == "created.marker_read" and item.get("lifecycle") == "active"
        for item in created
    )
    ok = (
        qwen_ok(reuse)
        and still_active
        and used(reuse, "created.marker_read")
        and MARKER in answer_text(reuse)
    )
    write_run("P15-03", reuse, {"created": created})
    summary.append(
        record(
            "P15-03",
            reuse_goal,
            "PASS" if ok else "FAIL",
            json.dumps({"created": created, "answer": answer_text(reuse)[:300]}, ensure_ascii=False),
            reuse,
        )
    )

    (OUT / "summary.json").write_text(json.dumps(summary, ensure_ascii=False, indent=2), encoding="utf-8")
    failed = [item["scenario_id"] for item in summary if item["result"] != "PASS"]
    print(json.dumps({"total": len(summary), "failed": failed}, ensure_ascii=False), flush=True)
    return 1 if failed else 0


if __name__ == "__main__":
    raise SystemExit(main())
