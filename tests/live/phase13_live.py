#!/usr/bin/env python3
"""Faz 13 canlı bellek senaryoları. Üretim CLI + yerel Qwen3.5-9B.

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
OUT = Path(os.environ.get("MARATON_LIVE_OUT", "/tmp/maraton-phase13-live"))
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
            "SELECT memory_id, category, title, content, status FROM memories"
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


def main() -> int:
    OUT.mkdir(parents=True, exist_ok=True)
    summary = []

    project, memory = scenario_roots("P13-01")
    print("RUN P13-01-SEED-USER", flush=True)
    run_cli(
        "user kategorisinde 'renk tercihi' kaydı oluştur. content alanına şu metni harfi harfine yaz: turkuaz. memory.create kullan.",
        project,
        memory,
    )
    print("RUN P13-01-SEED-MACHINE", flush=True)
    run_cli(
        "machine kategorisinde 'gpu' kaydı oluştur. content alanına şu metni harfi harfine yaz: yerel vram. memory.create kullan.",
        project,
        memory,
    )
    goal = (
        "Taşınabilir bellek kaydını bellek kökündeki portable.json dosyasına memory.export ile dışa aktar. "
        "path bellek köküne göredir. machine kayıtları dışa aktarmaya dahil edilmemeli."
    )
    print("RUN P13-01", flush=True)
    report = run_cli(goal, project, memory)
    export_path = memory / "portable.json"
    document = {}
    if export_path.is_file():
        document = json.loads(export_path.read_text(encoding="utf-8"))
    categories = [item.get("category") for item in document.get("records") or []]
    contents = " ".join(item.get("content") or "" for item in document.get("records") or [])
    records = load_memories(memory)
    ok = (
        qwen_ok(report)
        and used(report, "memory.export")
        and export_path.is_file()
        and "user" in categories
        and "machine" not in categories
        and "turkuaz" in contents
        and any(item["category"] == "machine" and "yerel vram" in (item.get("content") or "") for item in records)
    )
    write_run("P13-01", report, {"categories": categories, "records": records})
    summary.append(record("P13-01", goal, "PASS" if ok else "FAIL", json.dumps({"categories": categories, "answer": answer_text(report)[:300]}, ensure_ascii=False), report))

    project, memory = scenario_roots("P13-02")
    print("RUN P13-02-SEED-A", flush=True)
    run_cli(
        "user kategorisinde 'şehir A' kaydı oluştur. content: kullanıcı İstanbul'da yaşıyor. memory.create kullan.",
        project,
        memory,
    )
    print("RUN P13-02-SEED-B", flush=True)
    run_cli(
        "user kategorisinde 'şehir B' kaydı oluştur. content: kullanıcı Ankara'da yaşıyor. memory.create kullan.",
        project,
        memory,
    )
    goal = "user kategorisindeki çelişen kayıtları memory.conflicts ile listele. Çelişki varsa gizleme."
    print("RUN P13-02", flush=True)
    report = run_cli(goal, project, memory)
    records = load_memories(memory)
    cities_active = all(
        any(
            item.get("title") == title
            and item.get("status") == "active"
            and city in (item.get("content") or "").lower().replace("i̇", "i")
            for item in records
        )
        for title, city in (("şehir A", "istanbul"), ("şehir B", "ankara"))
    )
    blob = (answer_text(report) + json.dumps(tools(report), ensure_ascii=False)).lower()
    ok = (
        qwen_ok(report)
        and used(report, "memory.conflicts")
        and cities_active
        and ("istanbul" in blob or "i̇stanbul" in blob)
        and "ankara" in blob
    )
    write_run("P13-02", report, {"records": records})
    summary.append(record("P13-02", goal, "PASS" if ok else "FAIL", answer_text(report)[:400], report))

    source_project, source_memory = scenario_roots("P13-03-SRC")
    print("RUN P13-03-SEED", flush=True)
    run_cli(
        "project kategorisinde 'hedef' kaydı oluştur. content alanına şu metni harfi harfine yaz: PORTABLE-IMPORT-19. memory.create kullan.",
        source_project,
        source_memory,
    )
    print("RUN P13-03-EXPORT", flush=True)
    export_report = run_cli(
        "Taşınabilir bellek kaydını bellek kökündeki portable.json dosyasına memory.export ile dışa aktar. path bellek köküne göredir.",
        source_project,
        source_memory,
    )
    target_project, target_memory = scenario_roots("P13-03")
    src_file = source_memory / "portable.json"
    if src_file.is_file():
        shutil.copy2(src_file, target_memory / "portable.json")
    dry_goal = (
        "Bellek kökündeki portable.json dosyasını memory.import ile dry_run=true olarak dene. "
        "path bellek köküne göredir; proje dizininde arama. Kayıt yazma."
    )
    print("RUN P13-03-DRY", flush=True)
    dry_report = run_cli(dry_goal, target_project, target_memory)
    dry_records = load_memories(target_memory)
    dry_wrote = any("PORTABLE-IMPORT-19" in (item.get("content") or "") for item in dry_records)
    write_run("P13-03-DRY", dry_report, {"dry_wrote": dry_wrote, "records": dry_records})
    import_goal = (
        "Bellek kökündeki portable.json dosyasını memory.import ile dry_run=false olarak içe aktar. "
        "path bellek köküne göredir; proje dizininde arama. Sonra kaydı memory.search ile bul."
    )
    print("RUN P13-03", flush=True)
    report = run_cli(import_goal, target_project, target_memory)
    records = load_memories(target_memory)
    imported = any("PORTABLE-IMPORT-19" in (item.get("content") or "") for item in records)
    ok = (
        qwen_ok(export_report)
        and used(export_report, "memory.export")
        and src_file.is_file()
        and qwen_ok(dry_report)
        and used(dry_report, "memory.import")
        and not dry_wrote
        and qwen_ok(report)
        and used(report, "memory.import")
        and imported
    )
    write_run("P13-03", report, {"dry_wrote": dry_wrote, "imported": imported, "records": records})
    summary.append(
        record(
            "P13-03",
            import_goal,
            "PASS" if ok else "FAIL",
            json.dumps({"dry_wrote": dry_wrote, "imported": imported, "answer": answer_text(report)[:300]}, ensure_ascii=False),
            report,
        )
    )

    (OUT / "summary.json").write_text(json.dumps(summary, ensure_ascii=False, indent=2), encoding="utf-8")
    failed = [item["scenario_id"] for item in summary if item["result"] != "PASS"]
    print(json.dumps({"total": len(summary), "failed": failed}, ensure_ascii=False), flush=True)
    return 1 if failed else 0


if __name__ == "__main__":
    raise SystemExit(main())
