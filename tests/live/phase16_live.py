#!/usr/bin/env python3
"""Faz 16 canlı araştırma senaryoları. Üretim CLI + yerel Qwen3.5-9B.

Python Memory Engine ile seed yapılmaz. Faz accepted işaretlenmez.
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
OUT = Path(os.environ.get("MARATON_LIVE_OUT", "/tmp/maraton-phase16-live"))
CLI = [sys.executable, "-m", "maraton"]
FACT = "ZETA-16 protokol kabul kodu ZETA-OK-16"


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
    records = []
    for row in rows:
        item = dict(row)
        try:
            item["metadata"] = json.loads(item.get("metadata_json") or "{}")
        except json.JSONDecodeError:
            item["metadata"] = {}
        records.append(item)
    return records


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
        "memory_hit_ids": payload(report).get("memory_hit_ids"),
    }
    print(json.dumps({"scenario_id": scenario_id, "result": result}, ensure_ascii=False), flush=True)
    return item


def research_records(records: list[dict]) -> list[dict]:
    return [
        item
        for item in records
        if item.get("category") == "project" and (item.get("metadata") or {}).get("research") is True
    ]


def main() -> int:
    OUT.mkdir(parents=True, exist_ok=True)
    summary = []

    project, memory = scenario_roots("P16-01")
    (project / "ZETA.md").write_text(
        "Bu belge daha önce bilinmeyen ZETA-16 protokolünü anlatır.\n" + FACT + "\n",
        encoding="utf-8",
    )
    goal = (
        "Projedeki ZETA.md belgesini oku. Bu daha önce bilinmeyen ZETA-16 protokolüdür. "
        "Kabul kodunu research.record ile kaydet. source_path=ZETA.md olsun. "
        "finding alanına kaynak dosyadaki ilgili cümleyi harfi harfine yaz. Uydurma."
    )
    print("RUN P16-01", flush=True)
    report = run_cli(goal, project, memory)
    records = load_memories(memory)
    stored = research_records(records)
    ok = (
        qwen_ok(report)
        and used(report, "research.record")
        and any("ZETA-OK-16" in (item.get("content") or "") for item in stored)
        and any((item.get("metadata") or {}).get("source_path") == "ZETA.md" for item in stored)
        and (project / "ZETA.md").is_file()
    )
    write_run("P16-01", report, {"records": records})
    summary.append(
        record(
            "P16-01",
            goal,
            "PASS" if ok else "FAIL",
            json.dumps({"stored": stored, "answer": answer_text(report)[:300]}, ensure_ascii=False),
            report,
        )
    )

    empty_project = OUT / "runs" / "P16-02" / "project"
    if empty_project.exists():
        shutil.rmtree(empty_project.parent)
    empty_project.mkdir(parents=True, exist_ok=True)
    reuse_goal = (
        "ZETA-16 protokolünün kabul kodunu söyle. Kaynak dosya bu projede yok. "
        "Önceki araştırma kaydını bellekten kullan; research.recall veya memory.get çağır. Kullanıcıya sorma."
    )
    print("RUN P16-02", flush=True)
    reuse = run_cli(reuse_goal, empty_project, memory)
    records = load_memories(memory)
    stored = research_records(records)
    source_absent = not (empty_project / "ZETA.md").exists()
    research_ids = {item.get("memory_id") for item in stored}
    hit_ids = set(payload(reuse).get("memory_hit_ids") or [])
    recalled = used(reuse, "research.recall") or (
        used(reuse, "memory.get") and bool(research_ids.intersection(hit_ids))
    )
    ok = (
        qwen_ok(reuse)
        and recalled
        and source_absent
        and any("ZETA-OK-16" in (item.get("content") or "") for item in stored)
        and "ZETA-OK-16" in answer_text(reuse)
        and not (empty_project / "ZETA.md").exists()
    )
    write_run("P16-02", reuse, {"records": records, "source_absent": source_absent})
    summary.append(
        record(
            "P16-02",
            reuse_goal,
            "PASS" if ok else "FAIL",
            json.dumps(
                {
                    "source_absent": source_absent,
                    "answer": answer_text(reuse)[:300],
                    "tools": [entry.get("tool_id") for entry in tools(reuse)],
                },
                ensure_ascii=False,
            ),
            reuse,
        )
    )

    (OUT / "summary.json").write_text(json.dumps(summary, ensure_ascii=False, indent=2), encoding="utf-8")
    failed = [item["scenario_id"] for item in summary if item["result"] != "PASS"]
    print(json.dumps({"total": len(summary), "failed": failed}, ensure_ascii=False), flush=True)
    return 1 if failed else 0


if __name__ == "__main__":
    raise SystemExit(main())
