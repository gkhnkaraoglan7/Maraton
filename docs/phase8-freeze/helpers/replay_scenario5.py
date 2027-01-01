#!/usr/bin/env python3
"""Copy live GUI evidence and run frozen Scenario 5 rejection cases. Not a product test."""
from __future__ import annotations

import argparse
import os
import shutil
import sqlite3
import subprocess
import sys
import time
from datetime import datetime, timezone
from pathlib import Path


def copy_project(source: Path, dest: Path) -> None:
    if dest.exists():
        shutil.rmtree(dest)
    shutil.copytree(source, dest)


def tamper_hash(project: Path) -> None:
    db = project / "evidence/index/maraton_evidence.sqlite3"
    con = sqlite3.connect(db)
    con.execute("update evidence set content_hash = ?", ("0" * 64,))
    con.commit()
    con.close()


def rewrite_task(project: Path) -> None:
    db = project / "evidence/index/maraton_evidence.sqlite3"
    con = sqlite3.connect(db)
    con.execute("update evidence set task_id = ?", ("task-other-live",))
    con.commit()
    con.close()


def collected_at(project: Path) -> str:
    db = project / "evidence/index/maraton_evidence.sqlite3"
    con = sqlite3.connect(db)
    value = con.execute("select collected_at from evidence").fetchone()[0]
    con.close()
    return value


def run_case(helper: Path, project: Path, mode: str, window: str, repo: Path) -> None:
    env = os.environ.copy()
    env["MARATON_ROOT"] = str(repo)
    subprocess.check_call(
        [sys.executable, str(helper), str(project), mode, window],
        env=env,
    )


def main() -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("--source", required=True)
    parser.add_argument("--work", required=True)
    parser.add_argument("--window", required=True)
    parser.add_argument("--repo", required=True)
    parser.add_argument("--stale-wait-seconds", type=int, default=0)
    args = parser.parse_args()

    repo = Path(args.repo).resolve()
    helper = Path(__file__).resolve().parent / "scenario5_case.py"
    source = Path(args.source).resolve()
    work = Path(args.work).resolve()
    work.mkdir(parents=True, exist_ok=True)

    if args.stale_wait_seconds > 0:
        stale = work / "stale-wait"
        copy_project(source, stale)
        stamp = collected_at(stale)
        collected = datetime.fromisoformat(stamp.replace("Z", "+00:00"))
        print("STALE_WAIT_START", datetime.now().astimezone().isoformat())
        print("COLLECTED_AT", stamp)
        while True:
            age = (datetime.now(timezone.utc) - collected).total_seconds()
            print("age_sec", round(age, 1), flush=True)
            if age > args.stale_wait_seconds:
                break
            time.sleep(5)
        print("STALE_REVERIFY", datetime.now().astimezone().isoformat())
        run_case(helper, stale, "baseline", args.window, repo)
        print("STALE_WAIT_END", datetime.now().astimezone().isoformat())
        return 0

    cases = {
        "baseline": None,
        "other-task": None,
        "tamper-hash": tamper_hash,
        "model": None,
        "other-task-rewritten": rewrite_task,
    }
    print("S5_START", datetime.now().astimezone().isoformat())
    for name, mutate in cases.items():
        dest = work / name
        copy_project(source, dest)
        if mutate is not None:
            mutate(dest)
        print(f"=== {name} ===")
        mode = "baseline" if name == "other-task-rewritten" else name
        run_case(helper, dest, mode, args.window, repo)
    print("S5_END", datetime.now().astimezone().isoformat())
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
