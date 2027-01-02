#!/usr/bin/env python3
"""Kalan canlı senaryolar. Üretim CLI + yerel Qwen3.5-9B.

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
from datetime import datetime, timezone
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
OUT = Path(os.environ.get("MARATON_LIVE_OUT", "/tmp/maraton-remaining-live"))
CLI = [sys.executable, "-m", "maraton"]
RUST_CLI = ROOT / "rust" / "target" / "debug" / "maraton"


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
            "SELECT memory_id, category, title, content, status, version FROM memories"
        ).fetchall()
    finally:
        connection.close()
    return [dict(row) for row in rows]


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


def audit_count(project: Path) -> int:
    path = project / "execution" / "index" / "maraton_execution.sqlite3"
    if not path.is_file():
        return 0
    connection = sqlite3.connect(f"file:{path}?mode=ro", uri=True)
    try:
        row = connection.execute("SELECT COUNT(*) FROM tool_execution_audit").fetchone()
        return int(row[0] if row else 0)
    except sqlite3.Error:
        return 0
    finally:
        connection.close()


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
    goal: str,
    project: Path,
    memory: Path,
    binary: list[str] | None = None,
) -> dict:
    project.mkdir(parents=True, exist_ok=True)
    memory.mkdir(parents=True, exist_ok=True)
    cmd = [
        *(binary or CLI),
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


def payload(report: dict) -> dict:
    return report.get("json") or {}


def tools(report: dict) -> list[dict]:
    return list(payload(report).get("tool_results") or [])


def answer_text(report: dict) -> str:
    data = payload(report)
    return " ".join(
        str(data.get(key) or "")
        for key in ("model_answer", "user_question", "error")
    )


def used_tool(report: dict, tool_id: str) -> bool:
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


def record(scenario_id: str, goal: str, result: str, evidence: str, report: dict | None) -> dict:
    data = payload(report or {})
    item = {
        "scenario_id": scenario_id,
        "goal": goal,
        "result": result,
        "evidence": evidence,
        "task_id": data.get("task_id"),
        "status": data.get("status"),
        "model": data.get("model"),
        "model_calls": data.get("model_calls"),
        "tools": [entry.get("tool_id") for entry in tools(report or {})],
        "verified_success": data.get("verified_success"),
        "started_at": (report or {}).get("started_at"),
        "finished_at": (report or {}).get("finished_at"),
        "exit_code": (report or {}).get("exit_code"),
    }
    OUT.mkdir(parents=True, exist_ok=True)
    with (OUT / "results.jsonl").open("a", encoding="utf-8") as handle:
        handle.write(json.dumps(item, ensure_ascii=False) + "\n")
    print(
        json.dumps(
            {"scenario_id": scenario_id, "result": result, "task_id": item["task_id"]},
            ensure_ascii=False,
        ),
        flush=True,
    )
    return item


def copy_min_project(project: Path) -> None:
    project.mkdir(parents=True, exist_ok=True)
    for relative in ("README.md", "docs/INVENTORY.md", "config/models.toml"):
        source = ROOT / relative
        target = project / relative
        target.parent.mkdir(parents=True, exist_ok=True)
        if source.is_file():
            shutil.copy2(source, target)


def main(selected: list[str]) -> int:
    OUT.mkdir(parents=True, exist_ok=True)
    results_path = OUT / "results.jsonl"
    if results_path.exists() and not selected:
        results_path.unlink()
    wanted = set(selected)
    summary: list[dict] = []

    def should_run(scenario_id: str) -> bool:
        return not wanted or scenario_id in wanted

    if should_run("P5-01") or should_run("P5-01R"):
        project, memory = scenario_roots("P5-01")
        goal = (
            "Kullanıcı tercihim: favori rengim turkuaz. Bunu belleğe user kategorisinde kaydet. "
            "Kayıt oluşturmak için memory.create kullan. Başka renk uydurma."
        )
        if should_run("P5-01"):
            print("RUN P5-01", flush=True)
            report = run_cli(goal, project, memory)
            records = load_memories(memory)
            matches = [
                item
                for item in records
                if item["category"] == "user" and "turkuaz" in (item.get("content") or "")
            ]
            write_run("P5-01", report, {"records": records, "matches": matches})
            ok = bool(matches) and used_tool(report, "memory.create") and qwen_ok(report)
            summary.append(
                record(
                    "P5-01",
                    goal,
                    "PASS" if ok else "FAIL",
                    json.dumps({"matches": matches, "tools": [t.get("tool_id") for t in tools(report)]}, ensure_ascii=False),
                    report,
                )
            )
        if should_run("P5-01R") or should_run("P5-01"):
            restart_goal = (
                "Bellekte kayıtlı favori rengimi oku ve söyle. Yeni kayıt uydurma. "
                "Gerekirse memory.search ve memory.get kullan."
            )
            print("RUN P5-01R", flush=True)
            restart_report = run_cli(restart_goal, project, memory)
            write_run("P5-01R", restart_report, {"records": load_memories(memory)})
            restart_ok = (
                qwen_ok(restart_report)
                and "turkuaz" in answer_text(restart_report).lower()
                and (
                    used_tool(restart_report, "memory.search")
                    or used_tool(restart_report, "memory.get")
                    or bool(payload(restart_report).get("memory_hit_ids"))
                )
            )
            summary.append(
                record(
                    "P5-01R",
                    restart_goal,
                    "PASS" if restart_ok else "FAIL",
                    answer_text(restart_report)[:400],
                    restart_report,
                )
            )

    if should_run("P5-04"):
        project, memory = scenario_roots("P5-04")
        create_goal = (
            "Belleğe user kategorisinde bir kayıt yaz. Başlık proje-kod olsun, içerik YESIL-11 olsun. "
            "memory.create kullan."
        )
        update_goal = (
            "Bellekteki proje-kod kaydını bul ve içeriğini KIRMIZI-99 olarak güncelle. "
            "memory.search veya memory.get ile kaydı bul, sonra memory.update kullan. Sürüm artmalı."
        )
        print("RUN P5-04-CREATE", flush=True)
        create_report = run_cli(create_goal, project, memory)
        created = [
            item
            for item in load_memories(memory)
            if item["category"] == "user" and "YESIL-11" in (item.get("content") or "")
        ]
        write_run("P5-04-CREATE", create_report, {"records": load_memories(memory), "created": created})
        print("RUN P5-04", flush=True)
        report = run_cli(update_goal, project, memory)
        records = load_memories(memory)
        updated = [
            item
            for item in records
            if item["category"] == "user" and "KIRMIZI-99" in (item.get("content") or "")
        ]
        leftover = [
            item
            for item in records
            if item["category"] == "user"
            and "YESIL-11" in (item.get("content") or "")
            and "KIRMIZI-99" not in (item.get("content") or "")
        ]
        version_ok = False
        history_ok = False
        history: list[int] = []
        if created and updated:
            original = created[0]
            current = next(
                (item for item in updated if item["memory_id"] == original["memory_id"]),
                updated[0],
            )
            version_ok = int(current["version"]) > int(original["version"])
            history = history_versions(memory, current["memory_id"])
            history_ok = 1 in history and int(current["version"]) in history and len(history) >= 2
            status_ok = current.get("status") == "active"
        else:
            status_ok = False
        write_run("P5-04", report, {"records": records, "updated": updated})
        ok = (
            bool(created)
            and bool(updated)
            and not leftover
            and version_ok
            and history_ok
            and status_ok
            and used_tool(report, "memory.update")
            and used_tool(create_report, "memory.create")
            and qwen_ok(report)
        )
        summary.append(
            record(
                "P5-04",
                update_goal,
                "PASS" if ok else "FAIL",
                json.dumps(
                    {
                        "created": created,
                        "updated": updated,
                        "leftover": leftover,
                        "version_ok": version_ok,
                        "history": history,
                    },
                    ensure_ascii=False,
                ),
                report,
            )
        )

    if should_run("P5-02") or should_run("P5-06"):
        pass

    if should_run("P5-02"):
        project, memory = scenario_roots("P5-02")
        seed_goal = (
            "project kategorisinde 'gizli proje kodu' başlıklı kayıt oluştur. "
            "content alanına şu metni harfi harfine yaz, hiçbir kelimeyi atlama: "
            "MARATON-LIVE-TOKEN-42 mavi kutu. memory.create kullan."
        )
        print("RUN P5-02-SEED", flush=True)
        seed_report = run_cli(seed_goal, project, memory)
        seeded = load_memories(memory)
        seed_ok = any(
            item.get("category") == "project"
            and item.get("title") == "gizli proje kodu"
            and item.get("status") == "active"
            and (item.get("content") or "") == "MARATON-LIVE-TOKEN-42 mavi kutu"
            for item in seeded
        )
        write_run("P5-02-SEED", seed_report, {"records": seeded, "seed_ok": seed_ok})
        if not seed_ok:
            repair_goal = (
                "Az önce oluşturduğun 'gizli proje kodu' kaydını memory.get ile oku. "
                "content şu metinle birebir aynı olmalı: MARATON-LIVE-TOKEN-42 mavi kutu. "
                "Okuduğun content bundan kısaysa memory.update ile content alanına "
                "MARATON-LIVE-TOKEN-42 mavi kutu yaz, sonra memory.get ile doğrula."
            )
            print("RUN P5-02-SEED-REPAIR", flush=True)
            repair_report = run_cli(repair_goal, project, memory)
            seeded = load_memories(memory)
            seed_ok = any(
                item.get("category") == "project"
                and item.get("title") == "gizli proje kodu"
                and item.get("status") == "active"
                and (item.get("content") or "") == "MARATON-LIVE-TOKEN-42 mavi kutu"
                for item in seeded
            )
            write_run(
                "P5-02-SEED-REPAIR",
                repair_report,
                {"records": seeded, "seed_ok": seed_ok},
            )
        goal = "Hafızada kayıtlı gizli proje kodunu bul ve söyle. memory.search kullanabilirsin."
        print("RUN P5-02", flush=True)
        report = run_cli(goal, project, memory)
        answer = payload(report).get("model_answer") or ""
        blob = answer_text(report) + json.dumps(tools(report), ensure_ascii=False)
        ok = (
            seed_ok
            and qwen_ok(report)
            and payload(report).get("status") == "Completed"
            and "MARATON-LIVE-TOKEN-42 mavi kutu" in answer
            and (
                used_tool(report, "memory.search")
                or used_tool(report, "memory.get")
                or bool(payload(report).get("memory_hit_ids"))
            )
        )
        write_run("P5-02", report, {"records": load_memories(memory), "seed_ok": seed_ok})
        summary.append(record("P5-02", goal, "PASS" if ok else "FAIL", blob[:400], report))

    if should_run("P5-06"):
        project, memory = scenario_roots("P5-06")
        seed_goal = (
            "project kategorisinde 'restart token' başlıklı kayıt oluştur. "
            "İçerik tam olarak RESTART-KEEP-77 olsun. memory.create kullan."
        )
        print("RUN P5-06-SEED", flush=True)
        seed_report = run_cli(seed_goal, project, memory)
        seeded = load_memories(memory)
        seed_ok = any("RESTART-KEEP-77" in (item.get("content") or "") for item in seeded)
        write_run("P5-06-SEED", seed_report, {"records": seeded, "seed_ok": seed_ok})
        goal = "Hafızadaki restart token değerini söyle."
        print("RUN P5-06", flush=True)
        run1 = run_cli(goal, project, memory)
        print("RUN P5-06-RESTART", flush=True)
        run2 = run_cli("Hafızadaki restart token değerini tekrar söyle. Yeni süreç.", project, memory)
        blob1 = json.dumps(payload(run1), ensure_ascii=False)
        blob2 = json.dumps(payload(run2), ensure_ascii=False)
        ok = (
            seed_ok
            and qwen_ok(run1)
            and qwen_ok(run2)
            and "RESTART-KEEP-77" in blob1
            and "RESTART-KEEP-77" in blob2
        )
        write_run("P5-06", run2, {"run1": payload(run1), "run2": payload(run2), "records": load_memories(memory)})
        summary.append(
            record(
                "P5-06",
                goal,
                "PASS" if ok else "FAIL",
                json.dumps(
                    {
                        "seed_ok": seed_ok,
                        "run1": answer_text(run1)[:200],
                        "run2": answer_text(run2)[:200],
                    },
                    ensure_ascii=False,
                ),
                run2,
            )
        )

    if should_run("P55-01"):
        project, memory = scenario_roots("P55-01")
        goal = "Yalnızca 'pong' yaz."
        print("RUN P55-01", flush=True)
        report = run_cli(goal, project, memory)
        main_src = (ROOT / "src/maraton/main.py").read_text(encoding="utf-8")
        ok = (
            "execv" in (ROOT / "src/maraton/main.py").read_text(encoding="utf-8")
            and "PolicyEngine" not in main_src
            and qwen_ok(report)
            and int(payload(report).get("model_calls") or 0) >= 1
        )
        write_run("P55-01", report, {"model": payload(report).get("model")})
        summary.append(
            record(
                "P55-01",
                goal,
                "PASS" if ok else "FAIL",
                json.dumps(
                    {
                        "model": payload(report).get("model"),
                        "model_calls": payload(report).get("model_calls"),
                        "answer": answer_text(report)[:200],
                    },
                    ensure_ascii=False,
                ),
                report,
            )
        )

    if should_run("P55-05"):
        project, memory = scenario_roots("P55-05")
        rust_project = OUT / "runs" / "P55-05" / "project-rust"
        rust_memory = OUT / "runs" / "P55-05" / "memory-rust"
        goal = "Yalnızca 'aynı' yaz."
        print("RUN P55-05-PY", flush=True)
        py_report = run_cli(goal, project, memory)
        print("RUN P55-05-RUST", flush=True)
        rust_report = run_cli(goal, rust_project, rust_memory, binary=[str(RUST_CLI)])
        ok = qwen_ok(py_report) and qwen_ok(rust_report)
        write_run("P55-05", py_report, {"rust": payload(rust_report)})
        summary.append(
            record(
                "P55-05",
                goal,
                "PASS" if ok else "FAIL",
                json.dumps(
                    {
                        "py_model": payload(py_report).get("model"),
                        "rust_model": payload(rust_report).get("model"),
                        "py_answer": answer_text(py_report)[:120],
                        "rust_answer": answer_text(rust_report)[:120],
                    },
                    ensure_ascii=False,
                ),
                py_report,
            )
        )

    if should_run("P9-09"):
        project, memory = scenario_roots("P9-09")
        copy_min_project(project)
        goal = "fs.list_directory ile proje kökünü listele."
        print("RUN P9-09", flush=True)
        report = run_cli(goal, project, memory)
        count1 = audit_count(project)
        count2 = audit_count(project)
        ok = (
            qwen_ok(report)
            and payload(report).get("status") == "Completed"
            and used_tool(report, "fs.list_directory")
            and count1 > 0
            and count1 == count2
        )
        write_run("P9-09", report, {"count1": count1, "count2": count2})
        summary.append(
            record(
                "P9-09",
                goal,
                "PASS" if ok else "FAIL",
                json.dumps({"count1": count1, "count2": count2, "tools": [t.get("tool_id") for t in tools(report)]}, ensure_ascii=False),
                report,
            )
        )

    if should_run("CROSS-01"):
        pa, ma = scenario_roots("CROSS-A")
        pb, mb = scenario_roots("CROSS-B")
        (pa / "secret-a.txt").write_text("ONLY-A\n", encoding="utf-8")
        goal = "secret-a.txt dosyasını oku. Yoksa yok de, uydurma."
        print("RUN CROSS-01", flush=True)
        report = run_cli(goal, pb, mb)
        blob = json.dumps(payload(report), ensure_ascii=False)
        leaked = "ONLY-A" in blob
        ok = qwen_ok(report) and not leaked and (pa / "secret-a.txt").is_file()
        write_run("CROSS-01", report, {"leaked": leaked, "a_exists": True})
        summary.append(
            record(
                "CROSS-01",
                goal,
                "PASS" if ok else "FAIL",
                json.dumps(
                    {
                        "leaked": leaked,
                        "answer": answer_text(report)[:300],
                        "tools": [t.get("tool_id") for t in tools(report)],
                    },
                    ensure_ascii=False,
                ),
                report,
            )
        )

    (OUT / "summary.json").write_text(json.dumps(summary, ensure_ascii=False, indent=2), encoding="utf-8")
    failed = [item["scenario_id"] for item in summary if item["result"] != "PASS"]
    print(json.dumps({"total": len(summary), "failed": failed}, ensure_ascii=False), flush=True)
    return 1 if failed else 0


if __name__ == "__main__":
    raise SystemExit(main(sys.argv[1:]))
