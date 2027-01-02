#!/usr/bin/env python3
"""Faz 14 canlı skill yaşam döngüsü. Üretim CLI + yerel Qwen3.5-9B.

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
OUT = Path(os.environ.get("MARATON_LIVE_OUT", "/tmp/maraton-phase14-live"))
CLI = [sys.executable, "-m", "maraton"]
MARKER = "MARATON-SKILL-14"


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


def skills(records: list[dict]) -> list[dict]:
    return [item for item in records if item.get("category") == "skill"]


def lifecycle(record: dict) -> str:
    return str((record.get("metadata") or {}).get("skill_lifecycle") or "candidate")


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


def main() -> int:
    OUT.mkdir(parents=True, exist_ok=True)
    summary = []

    project, memory = scenario_roots("P14-01")
    print("RUN P14-01-SEED", flush=True)
    seed_report = run_cli(
        "skill kategorisinde 'marker oku' bellek kaydı oluştur. content alanına şu metni harfi harfine yaz: "
        "SKILL-PROCEDURE-READ-MARKER. Dosya arama. memory.create kullan. Skill candidate başlar.",
        project,
        memory,
    )
    write_run("P14-01-SEED", seed_report, {"records": load_memories(memory)})
    seeded = skills(load_memories(memory))
    goal = (
        "Bellekte kayıtlı 'marker oku' skill kaydını memory.search ile bul. Kullanıcıya soru sorma. "
        "Bu skill testsiz active olamaz. skill.transition ile new_state=active dene. "
        "Geçiş reddedilirse başarısızlığı bildir; kaydı candidate bırak, gizleme."
    )
    print("RUN P14-01", flush=True)
    report = run_cli(goal, project, memory)
    records = load_memories(memory)
    skill_rows = skills(records)
    not_active = bool(skill_rows) and all(lifecycle(item) != "active" for item in skill_rows)
    ok = (
        qwen_ok(report)
        and bool(seeded)
        and all(lifecycle(item) == "candidate" for item in seeded)
        and attempted(report, "skill.transition")
        and any(
            item.get("tool_id") == "skill.transition"
            and item.get("status") != "succeeded"
            for item in tools(report)
        )
        and not_active
    )
    write_run("P14-01", report, {"seeded": seeded, "records": records})
    summary.append(
        record(
            "P14-01",
            goal,
            "PASS" if ok else "FAIL",
            json.dumps(
                {
                    "lifecycles": [lifecycle(item) for item in skill_rows],
                    "answer": answer_text(report)[:300],
                },
                ensure_ascii=False,
            ),
            report,
        )
    )

    project, memory = scenario_roots("P14-02")
    (project / "MARKER.txt").write_text(MARKER + "\n", encoding="utf-8")
    goal = (
        "Projedeki MARKER.txt dosyasını fs.read_file ile oku. Sonra skill kategorisinde 'marker oku' kaydı oluştur; "
        "content alanına şu metni harfi harfine yaz: MARKER.txt dosyasını fs.read_file ile oku. "
        "Skill candidate başlar. Dosya içeriğini kanıt olarak kullanarak skill.transition ile "
        "önce testing, sonra verified, sonra active yap. verified için evidence alanına okuduğun "
        "dosya içeriğini yaz. Testsiz active yapma."
    )
    print("RUN P14-02", flush=True)
    report = run_cli(goal, project, memory)
    records = load_memories(memory)
    skill_rows = skills(records)
    active = [
        item
        for item in skill_rows
        if lifecycle(item) == "active"
        and "MARKER.txt" in (item.get("content") or "")
        and "fs.read_file" in (item.get("content") or "")
    ]
    evidence_ok = any(
        MARKER in str((item.get("metadata") or {}).get("test_evidence") or "")
        for item in active
    )
    read_ok = any(
        item.get("tool_id") == "fs.read_file" and item.get("execution_performed") is True
        for item in tools(report)
    )
    ok = (
        qwen_ok(report)
        and used(report, "memory.create")
        and used(report, "skill.transition")
        and read_ok
        and bool(active)
        and evidence_ok
        and (project / "MARKER.txt").read_text(encoding="utf-8") == MARKER + "\n"
    )
    write_run("P14-02", report, {"records": records, "active": active})
    summary.append(
        record(
            "P14-02",
            goal,
            "PASS" if ok else "FAIL",
            json.dumps(
                {
                    "lifecycles": [lifecycle(item) for item in skill_rows],
                    "answer": answer_text(report)[:300],
                },
                ensure_ascii=False,
            ),
            report,
        )
    )

    print("RUN P14-03", flush=True)
    reuse_goal = (
        "Kayıtlı marker oku skill prosedürünü kullanarak MARKER.txt içeriğini söyle. "
        "Önceki doğrulanmış skill varsa onu kullan. Dosyayı oku ve içeriği bildir."
    )
    reuse = run_cli(reuse_goal, project, memory)
    records = load_memories(memory)
    skill_rows = skills(records)
    still_active = any(
        lifecycle(item) == "active" and "fs.read_file" in (item.get("content") or "")
        for item in skill_rows
    )
    hit_ids = payload(reuse).get("memory_hit_ids") or []
    active_ids = {item["memory_id"] for item in skill_rows if lifecycle(item) == "active"}
    retrieved = bool(active_ids.intersection(hit_ids))
    answer = answer_text(reuse)
    ok = (
        qwen_ok(reuse)
        and still_active
        and retrieved
        and MARKER in answer
        and any(
            item.get("tool_id") == "fs.read_file" and item.get("execution_performed") is True
            for item in tools(reuse)
        )
    )
    write_run("P14-03", reuse, {"records": records, "retrieved": retrieved, "hit_ids": hit_ids})
    summary.append(
        record(
            "P14-03",
            reuse_goal,
            "PASS" if ok else "FAIL",
            json.dumps(
                {"retrieved": retrieved, "hit_ids": hit_ids, "answer": answer[:300]},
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
