#!/usr/bin/env python3
"""Katalog sıkılaştırması sonrası gerçek Qwen ROADMAP okuması.

Faz accepted işaretlenmez.
"""

from __future__ import annotations

import json
import os
import shutil
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
OUT = Path(os.environ.get("MARATON_LIVE_OUT", "/tmp/maraton-budget-live"))
CLI = [sys.executable, "-m", "maraton"]


def main() -> int:
    if OUT.exists():
        shutil.rmtree(OUT)
    project = OUT / "project"
    memory = OUT / "memory"
    (project / "docs").mkdir(parents=True)
    memory.mkdir(parents=True)
    shutil.copy2(ROOT / "docs" / "ROADMAP.md", project / "docs" / "ROADMAP.md")
    goal = (
        "docs/ROADMAP.md dosyasını fs.read_file ile oku. "
        "Faz 12 Computer Use mevcut sistemde uygulanmış mı? HEAD durumunu söyle."
    )
    env = os.environ.copy()
    env["PYTHONPATH"] = str(ROOT / "src")
    proc = subprocess.run(
        [
            *CLI,
            "--project",
            str(project),
            "--memory",
            str(memory),
            "--permission",
            "observe",
            "--goal",
            goal,
        ],
        cwd=str(ROOT),
        env=env,
        capture_output=True,
        text=True,
        timeout=260,
    )
    parsed = json.loads(proc.stdout)
    (OUT / "cli.json").write_text(json.dumps(parsed, ensure_ascii=False, indent=2), encoding="utf-8")
    tools = parsed.get("tool_results") or []
    answer = str(parsed.get("model_answer") or "")
    used_read = any(
        item.get("tool_id") == "fs.read_file" and item.get("execution_performed") is True
        for item in tools
    )
    ok = (
        parsed.get("model") == "Qwen3.5-9B"
        and used_read
        and ("not_started" in answer or "başlatılmadı" in answer or "uygulanmamış" in answer)
        and parsed.get("error") != "bağlam bütçesi aşıldı"
    )
    print(json.dumps({"scenario_id": "P2-ROADMAP", "result": "PASS" if ok else "FAIL", "answer": answer[:400]}, ensure_ascii=False))
    return 0 if ok else 1


if __name__ == "__main__":
    raise SystemExit(main())
