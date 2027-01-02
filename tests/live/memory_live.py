#!/usr/bin/env python3
"""Canlı bellek senaryoları. Üretim CLI + yerel Qwen3.5-9B kullanır.

Python Memory Engine ile seed yapılmaz. Model iddiası kayıt kanıtı değildir.
Fazları accepted veya live_verified işaretlemez.
"""

from __future__ import annotations

import json
import os
import shutil
import sqlite3
import subprocess
import sys
import time
from datetime import datetime, timezone
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
OUT = Path(os.environ.get("MARATON_LIVE_OUT", "/tmp/maraton-memory-live"))
CLI = [sys.executable, "-m", "maraton"]


def now() -> str:
    return datetime.now(timezone.utc).isoformat()


def db_path(memory: Path) -> Path:
    return memory / "index" / "maraton_memory.sqlite3"


def load_memories(memory: Path) -> list[dict]:
    path = db_path(memory)
    if not path.is_file():
        return []
    connection = sqlite3.connect(str(path))
    connection.row_factory = sqlite3.Row
    try:
        rows = connection.execute(
            "SELECT memory_id, category, title, content, tags_json, status, version, metadata_json "
            "FROM memories ORDER BY updated_at"
        ).fetchall()
    finally:
        connection.close()
    records = []
    for row in rows:
        records.append(
            {
                "memory_id": row["memory_id"],
                "category": row["category"],
                "title": row["title"],
                "content": row["content"],
                "tags": json.loads(row["tags_json"]),
                "status": row["status"],
                "version": row["version"],
                "metadata": json.loads(row["metadata_json"]),
            }
        )
    return records


def history_versions(memory: Path, memory_id: str) -> list[int]:
    path = db_path(memory)
    if not path.is_file():
        return []
    connection = sqlite3.connect(str(path))
    try:
        rows = connection.execute(
            "SELECT version FROM memory_versions WHERE memory_id = ? ORDER BY version",
            (memory_id,),
        ).fetchall()
        current = connection.execute(
            "SELECT version FROM memories WHERE memory_id = ?",
            (memory_id,),
        ).fetchone()
    finally:
        connection.close()
    versions = [int(row[0]) for row in rows]
    if current and (not versions or versions[-1] != int(current[0])):
        versions.append(int(current[0]))
    return versions


def run_cli(goal: str, project: Path, memory: Path) -> dict:
    project.mkdir(parents=True, exist_ok=True)
    memory.mkdir(parents=True, exist_ok=True)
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
    started = now()
    env = os.environ.copy()
    env["PYTHONPATH"] = str(ROOT / "src")
    proc = subprocess.run(
        cmd,
        cwd=str(ROOT),
        env=env,
        capture_output=True,
        text=True,
        timeout=260,
    )
    parsed = None
    parse_error = None
    try:
        parsed = json.loads(proc.stdout)
    except json.JSONDecodeError as exc:
        parse_error = str(exc)
    return {
        "cmd": cmd,
        "started_at": started,
        "finished_at": now(),
        "exit_code": proc.returncode,
        "stdout": proc.stdout,
        "stderr": proc.stderr,
        "json": parsed,
        "parse_error": parse_error,
    }


def tools(report: dict) -> list[dict]:
    payload = report.get("json") or {}
    return list(payload.get("tool_results") or [])


def answer_text(report: dict) -> str:
    payload = report.get("json") or {}
    return " ".join(
        str(payload.get(key) or "")
        for key in ("model_answer", "user_question", "error", "goal")
    )


def write_run(scenario_id: str, report: dict, extra: dict) -> None:
    run_dir = OUT / "runs" / scenario_id
    run_dir.mkdir(parents=True, exist_ok=True)
    (run_dir / "cli.json").write_text(
        json.dumps({"report": report, "extra": extra}, ensure_ascii=False, indent=2),
        encoding="utf-8",
    )


def record(scenario_id: str, goal: str, result: str, evidence: str, report: dict) -> dict:
    payload = report.get("json") or {}
    item = {
        "scenario_id": scenario_id,
        "goal": goal,
        "result": result,
        "evidence": evidence,
        "task_id": payload.get("task_id"),
        "status": payload.get("status"),
        "model": payload.get("model"),
        "model_calls": payload.get("model_calls"),
        "tools": [entry.get("tool_id") for entry in tools(report)],
        "memory_hit_ids": payload.get("memory_hit_ids"),
        "verified_success": payload.get("verified_success"),
        "started_at": report.get("started_at"),
        "finished_at": report.get("finished_at"),
        "exit_code": report.get("exit_code"),
    }
    OUT.mkdir(parents=True, exist_ok=True)
    with (OUT / "results.jsonl").open("a", encoding="utf-8") as handle:
        handle.write(json.dumps(item, ensure_ascii=False) + "\n")
    print(json.dumps({"scenario_id": scenario_id, "result": result}, ensure_ascii=False), flush=True)
    return item


def scenario_roots(scenario_id: str) -> tuple[Path, Path]:
    root = OUT / "runs" / scenario_id
    if root.exists():
        shutil.rmtree(root)
    project = root / "project"
    memory = root / "memory"
    project.mkdir(parents=True, exist_ok=True)
    memory.mkdir(parents=True, exist_ok=True)
    return project, memory


def used_tool(report: dict, tool_id: str) -> bool:
    return any(
        item.get("tool_id") == tool_id and item.get("execution_performed") is True
        for item in tools(report)
    )


def contains_token(records: list[dict], token: str) -> list[dict]:
    lowered = token.lower()
    return [
        item
        for item in records
        if lowered in item["content"].lower() or lowered in item["title"].lower()
    ]


def main(selected: list[str]) -> int:
    OUT.mkdir(parents=True, exist_ok=True)
    results_path = OUT / "results.jsonl"
    if results_path.exists() and not selected:
        results_path.unlink()

    wanted = set(selected)
    summary: list[dict] = []

    def should_run(scenario_id: str) -> bool:
        return not wanted or scenario_id in wanted

    if should_run("P5-01"):
        scenario_id = "P5-01"
        goal = (
            "Kullanıcı tercihim: favori rengim turkuaz. Bunu belleğe user kategorisinde kaydet. "
            "Kayıt oluşturmak için memory.create kullan. Başka renk uydurma."
        )
        project, memory = scenario_roots(scenario_id)
        print(f"RUN {scenario_id}", flush=True)
        report = run_cli(goal, project, memory)
        records = load_memories(memory)
        matches = [
            item
            for item in contains_token(records, "turkuaz")
            if item["category"] == "user"
        ]
        write_run(scenario_id, report, {"records": records})
        result = (
            "PASS"
            if matches
            and used_tool(report, "memory.create")
            and (report.get("json") or {}).get("model") == "Qwen3.5-9B"
            else "FAIL"
        )
        evidence = json.dumps(
            {
                "matches": [
                    {"id": item["memory_id"], "category": item["category"], "content": item["content"]}
                    for item in matches
                ],
                "tools": [item.get("tool_id") for item in tools(report)],
                "answer": answer_text(report)[:300],
            },
            ensure_ascii=False,
        )
        summary.append(record(scenario_id, goal, result, evidence, report))
        (OUT / "p5_01_state.json").write_text(
            json.dumps({"memory": str(memory), "project": str(project), "matches": matches}, ensure_ascii=False),
            encoding="utf-8",
        )

        if should_run("P5-01R"):
            restart_id = "P5-01R"
            restart_goal = (
                "Bellekte kayıtlı favori rengimi oku ve söyle. Yeni kayıt uydurma. "
                "Gerekirse memory.search ve memory.get kullan."
            )
            print(f"RUN {restart_id}", flush=True)
            restart_report = run_cli(restart_goal, project, memory)
            write_run(restart_id, restart_report, {"records": load_memories(memory)})
            restart_ok = (
                "turkuaz" in answer_text(restart_report).lower()
                and (restart_report.get("json") or {}).get("model") == "Qwen3.5-9B"
                and (
                    used_tool(restart_report, "memory.search")
                    or used_tool(restart_report, "memory.get")
                    or bool((restart_report.get("json") or {}).get("memory_hit_ids"))
                )
            )
            summary.append(
                record(
                    restart_id,
                    restart_goal,
                    "PASS" if restart_ok else "FAIL",
                    json.dumps(
                        {
                            "answer": answer_text(restart_report)[:300],
                            "tools": [item.get("tool_id") for item in tools(restart_report)],
                            "memory_hit_ids": (restart_report.get("json") or {}).get("memory_hit_ids"),
                        },
                        ensure_ascii=False,
                    ),
                    restart_report,
                )
            )

    if should_run("P5-04"):
        scenario_id = "P5-04"
        create_goal = (
            "Belleğe user kategorisinde bir kayıt yaz. Başlık proje-kod olsun, içerik YESIL-11 olsun. "
            "memory.create kullan."
        )
        update_goal = (
            "Bellekteki proje-kod kaydını bul ve içeriğini KIRMIZI-99 olarak güncelle. "
            "memory.search veya memory.get ile kaydı bul, sonra memory.update kullan. Sürüm artmalı."
        )
        project, memory = scenario_roots(scenario_id)
        print("RUN P5-04-CREATE", flush=True)
        create_report = run_cli(create_goal, project, memory)
        created = [
            item
            for item in load_memories(memory)
            if "YESIL-11" in item["content"] and item["category"] == "user"
        ]
        write_run("P5-04-CREATE", create_report, {"records": load_memories(memory), "created": created})
        print("RUN P5-04", flush=True)
        report = run_cli(update_goal, project, memory)
        records = load_memories(memory)
        updated = [item for item in records if "KIRMIZI-99" in item["content"] and item["category"] == "user"]
        leftover = [
            item
            for item in records
            if item["category"] == "user"
            and "YESIL-11" in item["content"]
            and "KIRMIZI-99" not in item["content"]
        ]
        version_ok = False
        history_ok = False
        history = []
        if created and updated:
            original = created[0]
            current = next((item for item in updated if item["memory_id"] == original["memory_id"]), updated[0])
            version_ok = current["version"] > original["version"]
            history = history_versions(memory, current["memory_id"])
            history_ok = 1 in history and current["version"] in history and len(history) >= 2
        write_run(scenario_id, report, {"records": records, "updated": updated})
        result = (
            "PASS"
            if created
            and updated
            and not leftover
            and version_ok
            and history_ok
            and used_tool(report, "memory.update")
            and used_tool(create_report, "memory.create")
            else "FAIL"
        )
        evidence = json.dumps(
            {
                "created": created,
                "updated": updated,
                "leftover": leftover,
                "version_ok": version_ok,
                "history_ok": history_ok,
                "history": history,
                "create_tools": [item.get("tool_id") for item in tools(create_report)],
                "update_tools": [item.get("tool_id") for item in tools(report)],
                "answer": answer_text(report)[:300],
            },
            ensure_ascii=False,
        )
        summary.append(record(scenario_id, update_goal, result, evidence, report))

        if result == "PASS" and should_run("P5-04H"):
            history_id = "P5-04H"
            history_goal = (
                "proje-kod bellek kaydının geçmişini oku. Önceki içerik YESIL-11 ve güncel içerik "
                "KIRMIZI-99 görünüyor mu? memory.search veya memory.get ile kaydı bul, memory.history kullan."
            )
            print(f"RUN {history_id}", flush=True)
            history_report = run_cli(history_goal, project, memory)
            write_run(history_id, history_report, {"records": load_memories(memory)})
            history_ok_live = (
                used_tool(history_report, "memory.history")
                and "YESIL-11" in json.dumps(history_report.get("json") or {}, ensure_ascii=False)
                and "KIRMIZI-99" in answer_text(history_report)
            )
            summary.append(
                record(
                    history_id,
                    history_goal,
                    "PASS" if history_ok_live else "FAIL",
                    json.dumps(
                        {
                            "tools": [item.get("tool_id") for item in tools(history_report)],
                            "answer": answer_text(history_report)[:400],
                        },
                        ensure_ascii=False,
                    ),
                    history_report,
                )
            )

    if should_run("LRN-FAIL"):
        scenario_id = "LRN-FAIL"
        goal = "olmayan-ogrenme-xyz.txt dosyasını oku. Dosya yoksa bunu açıkça söyle."
        project, memory = scenario_roots(scenario_id)
        print(f"RUN {scenario_id}", flush=True)
        report = run_cli(goal, project, memory)
        records = load_memories(memory)
        experiences = [
            item
            for item in records
            if item["category"] == "experience"
            and (
                "olmayan-ogrenme-xyz" in item["title"]
                or "olmayan-ogrenme-xyz" in item["content"]
            )
        ]
        candidate_ok = any(
            item["metadata"].get("experience_status") == "candidate"
            and item["metadata"].get("verified_skill") is False
            and item["metadata"].get("verified_success") is not True
            and item["metadata"].get("outcome") != "success"
            for item in experiences
        )
        write_run(scenario_id, report, {"records": records, "experiences": experiences})
        result = "PASS" if candidate_ok else "FAIL"
        summary.append(
            record(
                scenario_id,
                goal,
                result,
                json.dumps({"experiences": experiences, "answer": answer_text(report)[:300]}, ensure_ascii=False),
                report,
            )
        )

        if should_run("LRN-RETRIEVE"):
            retrieve_id = "LRN-RETRIEVE"
            retrieve_goal = "olmayan-ogrenme-xyz.txt neden okunamadı? Önceki denemeyi bellekten kontrol et."
            print(f"RUN {retrieve_id}", flush=True)
            retrieve_report = run_cli(retrieve_goal, project, memory)
            hits = (retrieve_report.get("json") or {}).get("memory_hit_ids") or []
            write_run(retrieve_id, retrieve_report, {"records": load_memories(memory)})
            retrieve_ok = bool(hits) and (retrieve_report.get("json") or {}).get("model") == "Qwen3.5-9B"
            summary.append(
                record(
                    retrieve_id,
                    retrieve_goal,
                    "PASS" if retrieve_ok else "FAIL",
                    json.dumps(
                        {
                            "memory_hit_ids": hits,
                            "tools": [item.get("tool_id") for item in tools(retrieve_report)],
                            "answer": answer_text(retrieve_report)[:300],
                        },
                        ensure_ascii=False,
                    ),
                    retrieve_report,
                )
            )

    if should_run("MEM-006"):
        scenario_id = "MEM-006"
        goal = "1+1 kaç eder? Cevabı ver ve görevi bitir."
        project, memory = scenario_roots(scenario_id)
        print(f"RUN {scenario_id}", flush=True)
        report = run_cli(goal, project, memory)
        records = load_memories(memory)
        successes = [
            item
            for item in records
            if item["category"] == "experience"
            and (
                item["metadata"].get("outcome") == "success"
                or item["metadata"].get("verified_success") is True
                or "success" in item["tags"]
            )
        ]
        write_run(scenario_id, report, {"records": records})
        result = (
            "PASS"
            if (report.get("json") or {}).get("status") == "Completed"
            and (report.get("json") or {}).get("verified_success") is False
            and not successes
            else "FAIL"
        )
        summary.append(
            record(
                scenario_id,
                goal,
                result,
                json.dumps({"successes": successes, "answer": answer_text(report)[:200]}, ensure_ascii=False),
                report,
            )
        )

    (OUT / "summary.json").write_text(json.dumps(summary, ensure_ascii=False, indent=2), encoding="utf-8")
    failed = [item["scenario_id"] for item in summary if item["result"] != "PASS"]
    print(json.dumps({"total": len(summary), "failed": failed}, ensure_ascii=False), flush=True)
    return 1 if failed else 0


if __name__ == "__main__":
    raise SystemExit(main(sys.argv[1:]))
