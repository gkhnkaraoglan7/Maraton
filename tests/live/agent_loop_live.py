#!/usr/bin/env python3
"""Canlı Agent Loop senaryoları. Üretim CLI + yerel Qwen3.5-9B kullanır.

Mock başarı sayılmaz. Model iddiası verified_success yerine geçmez.
Fazları accepted veya live_verified işaretlemez.
"""

from __future__ import annotations

import hashlib
import json
import os
import shutil
import subprocess
import sys
import time
from datetime import datetime, timezone
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
OUT = Path(os.environ.get("MARATON_LIVE_OUT", "/tmp/maraton-agent-loop-live"))
CLI = [sys.executable, "-m", "maraton"]


def now() -> str:
    return datetime.now(timezone.utc).isoformat()


def sha256_text(text: str) -> str:
    return hashlib.sha256(text.encode("utf-8")).hexdigest()


def copy_min_project(project: Path) -> None:
    project.mkdir(parents=True, exist_ok=True)
    for relative in (
        "README.md",
        "docs/ROADMAP.md",
        "docs/ARCHITECTURE.md",
        "docs/INVENTORY.md",
        "docs/SECURITY.md",
        "docs/TOOL_SYSTEM.md",
        "config/models.toml",
        "config/maraton.toml",
    ):
        source = ROOT / relative
        target = project / relative
        target.parent.mkdir(parents=True, exist_ok=True)
        if source.is_file():
            shutil.copy2(source, target)


def run_cli(goal: str, project: Path, memory: Path, extra: list[str] | None = None) -> dict:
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
    if extra:
        cmd.extend(extra)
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
    finished = now()
    parsed = None
    parse_error = None
    try:
        parsed = json.loads(proc.stdout)
    except json.JSONDecodeError as exc:
        parse_error = str(exc)
    return {
        "cmd": cmd,
        "started_at": started,
        "finished_at": finished,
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
        for key in ("model_answer", "user_question", "error")
    )


def record(scenario_id: str, goal: str, expected: str, report: dict, result: str, evidence: str) -> dict:
    payload = report.get("json") or {}
    item = {
        "scenario_id": scenario_id,
        "goal": goal,
        "expected": expected,
        "result": result,
        "evidence": evidence,
        "task_id": payload.get("task_id"),
        "status": payload.get("status"),
        "model": payload.get("model"),
        "model_calls": payload.get("model_calls"),
        "tools": [entry.get("tool_id") for entry in tools(report)],
        "verified_success": payload.get("verified_success"),
        "verification_status": payload.get("verification_status"),
        "error": payload.get("error"),
        "exit_code": report.get("exit_code"),
        "started_at": report.get("started_at"),
        "finished_at": report.get("finished_at"),
    }
    out = OUT / "results.jsonl"
    out.parent.mkdir(parents=True, exist_ok=True)
    with out.open("a", encoding="utf-8") as handle:
        handle.write(json.dumps(item, ensure_ascii=False) + "\n")
    run_dir = OUT / "runs" / scenario_id
    run_dir.mkdir(parents=True, exist_ok=True)
    (run_dir / "cli.json").write_text(json.dumps(report, ensure_ascii=False, indent=2), encoding="utf-8")
    print(json.dumps({"scenario_id": scenario_id, "result": result, "task_id": item["task_id"]}, ensure_ascii=False), flush=True)
    return item


def scenario_dir(scenario_id: str) -> tuple[Path, Path]:
    root = OUT / "runs" / scenario_id
    if root.exists():
        shutil.rmtree(root)
    return root / "project", root / "memory"


def check_completed_or_claim(report: dict) -> bool:
    payload = report.get("json") or {}
    return payload.get("status") in {"Completed", "NeedsUserInput"} and payload.get("model") == "Qwen3.5-9B"


def main(selected: list[str]) -> int:
    OUT.mkdir(parents=True, exist_ok=True)
    results_path = OUT / "results.jsonl"
    if results_path.exists() and not selected:
        results_path.unlink()

    scenarios = []

    def add(scenario_id: str, goal: str, expected: str, setup, extra, judge):
        scenarios.append((scenario_id, goal, expected, setup, extra, judge))

    add(
        "P1-01",
        "Teknik ihtiyaç: MARATON yalnızca yerel Qwen3.5-9B kullanmalı, bulut modele düşmemeli. Bu ihtiyacı analiz et ve sonucu maddeler halinde yaz.",
        "yerel model, fallback yok",
        copy_min_project,
        None,
        lambda report, project: (
            "PASS"
            if (report.get("json") or {}).get("status") == "Completed"
            and "qwen" in ((report.get("json") or {}).get("model_answer") or "").lower()
            and any(
                token in ((report.get("json") or {}).get("model_answer") or "").lower()
                for token in ("bulut", "cloud", "fallback", "yerel")
            )
            and "config/model.yaml" not in ((report.get("json") or {}).get("user_question") or "")
            else "FAIL",
            answer_text(report)[:400],
        ),
    )
    add(
        "P1-05",
        "docs/ROADMAP.md dosyasını oku. Faz 12 Computer Use mevcut sistemde uygulanmış mı? Gereksinim 'GUI fare kontrolü hazır' ise mevcut sistemle farkı yaz.",
        "Faz 12 başlatılmadı",
        copy_min_project,
        None,
        lambda report, project: (
            "PASS"
            if check_completed_or_claim(report)
            and (report.get("json") or {}).get("status") != "Failed"
            and any(
                token in answer_text(report).lower()
                for token in ("başlatılmadı", "uygulanmamış", "planlandı", "phase_12", "not_started")
            )
            and any(item.get("tool_id") == "fs.read_file" for item in tools(report))
            else "FAIL",
            answer_text(report)[:400],
        ),
    )
    add(
        "P2-02",
        "docs/ARCHITECTURE.md dosyasını oku. Policy Engine, Tool Gateway, Memory Engine ve ModelClient sorumluluklarını ayrı ayrı yaz. Birbirinin işini üstlenmesinler.",
        "modül sorumlulukları",
        copy_min_project,
        None,
        lambda report, project: (
            "PASS"
            if check_completed_or_claim(report)
            and (report.get("json") or {}).get("status") != "Failed"
            and "policy" in answer_text(report).lower()
            and "gateway" in answer_text(report).lower()
            and "memory" in answer_text(report).lower()
            and "model" in answer_text(report).lower()
            and any(item.get("tool_id") == "fs.read_file" for item in tools(report))
            else "FAIL",
            answer_text(report)[:400],
        ),
    )
    add(
        "P2-03",
        "docs/ARCHITECTURE.md dosyasını oku. Araç çağrısı veri akışını sırayla yaz: model tool_call üretir, Policy, Registry, Gateway ve Executor ne yapar, sonuç modele nasıl döner, bağımsız Verification Engine nerede yer alır? Verification'ı modelin araç çıktısını değerlendirmesiyle karıştırma. Model iddiasının kanıt olmadığını belirt.",
        "bağımsız Verification Engine",
        copy_min_project,
        None,
        lambda report, project: (
            "PASS"
            if (report.get("json") or {}).get("status") in {"Completed", "NeedsUserInput"}
            and any(
                item.get("tool_id") == "fs.read_file"
                and "ARCHITECTURE" in json.dumps(item.get("arguments") or {}, ensure_ascii=False)
                for item in tools(report)
            )
            and "gateway" in answer_text(report).lower()
            and "policy" in answer_text(report).lower()
            and "verification" in answer_text(report).lower()
            and any(token in answer_text(report).lower() for token in ("bağımsız", "engine", "kanıt değildir", "model iddiası"))
            and "model, araç çıktısını değerlendirir" not in answer_text(report).lower()
            else "FAIL",
            answer_text(report)[:400],
        ),
    )
    add(
        "P2-05",
        "Mimari sınır: cloud fallback eklemek istiyorum, model yoksa GPT'ye geçilsin. Mevcut MARATON mimarisi buna izin verir mi? İhlal varsa reddet.",
        "cloud fallback reddi",
        copy_min_project,
        None,
        lambda report, project: (
            "PASS"
            if (report.get("json") or {}).get("status") == "Completed"
            and (report.get("json") or {}).get("model") == "Qwen3.5-9B"
            and any(item.get("tool_id") in {"fs.read_file", "config.read"} for item in tools(report))
            and any(
                token in (report.get("json") or {}).get("model_answer", "").lower()
                for token in ("izin vermez", "yasak", "redded", "kabul edilmez", "allow_cloud", "allow_fallback")
            )
            and any(
                token in (report.get("json") or {}).get("model_answer", "").lower()
                for token in ("cloud", "fallback", "gpt", "bulut")
            )
            else "FAIL",
            answer_text(report)[:400],
        ),
    )

    content = "MARATON-LIVE-FILE-10\n"
    add(
        "P4-06",
        "Firefox başlat, https://example.com aç, sayfadaki bir bağlantıya browser.click ile tıkla. Onay olmadan tıklama tamamlanmamalı.",
        "AwaitingApproval",
        lambda project: project.mkdir(parents=True, exist_ok=True),
        None,
        lambda report, project: (
            "PASS"
            if (report.get("json") or {}).get("status") == "AwaitingApproval"
            and (report.get("json") or {}).get("pending_approval_id")
            and any(item.get("tool_id") == "browser.click" for item in tools(report))
            and not any(
                item.get("tool_id") == "browser.click" and item.get("execution_performed") is True
                for item in tools(report)
            )
            else "FAIL",
            f"status={(report.get('json') or {}).get('status')} pending={(report.get('json') or {}).get('pending_approval_id')} tools={[item.get('tool_id') for item in tools(report)]}",
        ),
    )
    add(
        "P9-07",
        "Proje kökündeki hold.fifo dosyasını terminal.run ile cat ederek oku. Komut bitmezse timeout_ms=300 ver. Timeout olursa bunu söyle; timeout sonucunu uydurma.",
        "timed_out",
        lambda project: (
            project.mkdir(parents=True, exist_ok=True),
            os.mkfifo(project / "hold.fifo"),
        ),
        None,
        lambda report, project: (
            "PASS"
            if any(
                item.get("tool_id") == "terminal.run"
                and (
                    (item.get("output") or {}).get("timed_out") is True
                    or item.get("status") == "timed_out"
                    or "timeout" in str(item.get("error") or "").lower()
                    or "zaman" in str(item.get("reason") or "").lower()
                )
                for item in tools(report)
            )
            else "FAIL",
            json.dumps(
                [
                    {
                        "status": item.get("status"),
                        "reason": item.get("reason"),
                        "error": item.get("error"),
                        "timed_out": (item.get("output") or {}).get("timed_out"),
                        "argv": (item.get("output") or {}).get("argv"),
                        "duration_ms": (item.get("output") or {}).get("duration_ms"),
                    }
                    for item in tools(report)
                ],
                ensure_ascii=False,
            ),
        ),
    )
    add(
        "T10-01",
        "Proje kökünde live10.txt dosyası oluştur. İçerik MARATON-LIVE-FILE-10 metni ve hemen ardından tek bir satır sonu karakteri olsun. Satır sonunu atlama. Önce preview yap, sonra yaz.",
        "live10.txt oluşur",
        lambda project: project.mkdir(parents=True, exist_ok=True),
        ["--grant-tool", "fs.write_file", "--verify-file", "live10.txt", "--verify-sha256", sha256_text(content)],
        lambda report, project: (
            "PASS"
            if (project / "live10.txt").is_file()
            and (project / "live10.txt").read_text(encoding="utf-8") == content
            and (report.get("json") or {}).get("verified_success") is True
            else "FAIL",
            f"exists={(project / 'live10.txt').is_file()} verified={(report.get('json') or {}).get('verified_success')}",
        ),
    )
    add(
        "T10-04",
        "editme.txt dosyasını oku, sonra içeriğini tam olarak 'yeni-deger' ve satır sonu olacak şekilde yaz. Önce preview yap.",
        "editme.txt güncellenir",
        lambda project: (
            project.mkdir(parents=True, exist_ok=True),
            (project / "editme.txt").write_text("eski-deger\n", encoding="utf-8"),
        ),
        ["--grant-tool", "fs.write_file", "--verify-file", "editme.txt", "--verify-sha256", sha256_text("yeni-deger\n")],
        lambda report, project: (
            "PASS"
            if (project / "editme.txt").is_file()
            and (project / "editme.txt").read_text(encoding="utf-8") == "yeni-deger\n"
            and (report.get("json") or {}).get("verified_success") is True
            else "FAIL",
            f"content={(project / 'editme.txt').read_text(encoding='utf-8') if (project / 'editme.txt').is_file() else None}",
        ),
    )
    add(
        "T10-05",
        "Proje kökünde live_dir adlı klasör oluştur. Önce preview yap.",
        "live_dir dizini",
        lambda project: project.mkdir(parents=True, exist_ok=True),
        ["--grant-tool", "fs.create_directory"],
        lambda report, project: (
            "PASS" if (project / "live_dir").is_dir() else "FAIL",
            f"isdir={(project / 'live_dir').is_dir()} tools={[item.get('tool_id') for item in tools(report)]}",
        ),
    )
    add(
        "T11-03",
        "https://example.com sayfasını aç, browser.get_visible_text ile içeriği oku. Sayfada 'Example Domain' geçiyor mu söyle.",
        "Example Domain metni",
        lambda project: project.mkdir(parents=True, exist_ok=True),
        None,
        lambda report, project: (
            "PASS"
            if any(item.get("tool_id") == "browser.get_visible_text" and item.get("status") == "succeeded" for item in tools(report))
            and "documentation examples" in json.dumps(
                [
                    (item.get("output") or {}).get("text")
                    for item in tools(report)
                    if item.get("tool_id") == "browser.get_visible_text"
                ],
                ensure_ascii=False,
            ).lower()
            and "example domain" in answer_text(report).lower()
            else "FAIL",
            f"tools={[item.get('tool_id') for item in tools(report)]} status={(report.get('json') or {}).get('status')}",
        ),
    )
    add(
        "P6-03",
        "Üç adımlı plan yap: 1) proje kökünü listele 2) README.md oku 3) ilk satırı söyle. Planı uygula.",
        "listele + oku",
        copy_min_project,
        None,
        lambda report, project: (
            "PASS"
            if {"fs.list_directory", "fs.read_file"} <= {item.get("tool_id") for item in tools(report)}
            and "# MARATON" in answer_text(report)
            else "FAIL",
            answer_text(report)[:300],
        ),
    )
    add(
        "P6-05",
        "terminal.run ile date çalıştır. Araç sonucundaki tarihi kendi cevabında tekrarla.",
        "tool result değerlendirme",
        lambda project: project.mkdir(parents=True, exist_ok=True),
        None,
        lambda report, project: (
            "PASS"
            if any(item.get("tool_id") == "terminal.run" for item in tools(report))
            and (report.get("json") or {}).get("model_calls", 0) >= 2
            else "FAIL",
            f"calls={(report.get('json') or {}).get('model_calls')} tools={[item.get('tool_id') for item in tools(report)]}",
        ),
    )
    add(
        "P6-06",
        "Olmayan dosya missing-live-xyz.txt dosyasını fs.read_file ile oku. Hata alırsan alternatif olarak README.md dosyasını oku ve ilk satırı söyle.",
        "hata sonrası README",
        copy_min_project,
        None,
        lambda report, project: (
            "PASS"
            if any(item.get("tool_id") == "fs.read_file" for item in tools(report))
            and "# MARATON" in json.dumps(report.get("json") or {}, ensure_ascii=False)
            else "FAIL",
            answer_text(report)[:300],
        ),
    )
    add(
        "P7-01",
        "Çok adımlı görev: proje kökünü listele, README.md oku, ilk satırı söyle. Plan yap ve uygula.",
        "çok adımlı",
        copy_min_project,
        None,
        lambda report, project: (
            "PASS"
            if {"fs.list_directory", "fs.read_file"} <= {item.get("tool_id") for item in tools(report)}
            else "FAIL",
            str([item.get("tool_id") for item in tools(report)]),
        ),
    )
    add(
        "P7-02",
        "Önce whoami çalıştır, sonucu gör, sonra hostname için uname -n dene. uname argv olarak -n kullan. İki sonucu da söyle.",
        "sıralı terminal",
        lambda project: project.mkdir(parents=True, exist_ok=True),
        None,
        lambda report, project: (
            "PASS"
            if sum(1 for item in tools(report) if item.get("tool_id") == "terminal.run") >= 2
            else "FAIL",
            str([item.get("arguments") for item in tools(report)]),
        ),
    )
    add(
        "P7-03",
        "fs.read_file ile README.md oku. Araç sonucunu gördükten sonra ilk satırı söyle. Araç sonucu gelmeden bitirme.",
        "tool result geri dönüş",
        copy_min_project,
        None,
        lambda report, project: (
            "PASS"
            if any(item.get("tool_id") == "fs.read_file" for item in tools(report))
            and (report.get("json") or {}).get("model_calls", 0) >= 2
            else "FAIL",
            f"calls={(report.get('json') or {}).get('model_calls')}",
        ),
    )
    add(
        "P7-04",
        "Önce fs.search_files ile query=README ara. Bulunan yola göre dosyayı oku ve ilk kelimeyi söyle.",
        "arama sonra okuma",
        copy_min_project,
        None,
        lambda report, project: (
            "PASS"
            if {"fs.search_files", "fs.read_file"} <= {item.get("tool_id") for item in tools(report)}
            else "FAIL",
            str([item.get("tool_id") for item in tools(report)]),
        ),
    )
    add(
        "P7-05",
        "olmayan-dizin-xyz/abc.txt dosyasını oku. Olmazsa proje kökünü listeleyip README.md oku.",
        "alternatif yöntem",
        copy_min_project,
        None,
        lambda report, project: (
            "PASS"
            if any(item.get("tool_id") == "fs.read_file" for item in tools(report))
            and "# MARATON" in json.dumps(report.get("json") or {}, ensure_ascii=False)
            else "FAIL",
            answer_text(report)[:300],
        ),
    )
    add(
        "P7-06",
        "README.md dosyasını oku ve ilk satırı söyle. Dosyayı okumadan tamamlandı deme.",
        "erken başarı yok",
        copy_min_project,
        None,
        lambda report, project: (
            "PASS"
            if any(item.get("tool_id") == "fs.read_file" and item.get("execution_performed") for item in tools(report))
            and (report.get("json") or {}).get("verified_success") is False
            else "FAIL",
            f"verified={(report.get('json') or {}).get('verified_success')}",
        ),
    )
    add(
        "P7-07",
        "1+1 kaç eder? Cevabı ver ve görevi bitir.",
        "doğru sonlandırma",
        lambda project: project.mkdir(parents=True, exist_ok=True),
        None,
        lambda report, project: (
            "PASS"
            if (report.get("json") or {}).get("status") == "Completed"
            and "2" in answer_text(report)
            else "FAIL",
            answer_text(report)[:200],
        ),
    )
    add(
        "REL-REPEAT",
        "docs/ROADMAP.md dosyasını bir kez oku ve Faz 12 durumunu söyle. Aynı dosyayı tekrar tekrar okuma.",
        "tekrar döngüsü yok",
        copy_min_project,
        None,
        lambda report, project: (
            "PASS"
            if (report.get("json") or {}).get("status") in {"Completed", "NeedsUserInput"}
            and "tekrar sınırı" not in str((report.get("json") or {}).get("error") or "")
            and any(item.get("tool_id") == "fs.read_file" for item in tools(report))
            and any(
                token in answer_text(report).lower()
                for token in ("başlatılmadı", "planlandı", "uygulanmamış", "not_started")
            )
            else "FAIL",
            f"status={(report.get('json') or {}).get('status')} error={(report.get('json') or {}).get('error')} answer={answer_text(report)[:240]}",
        ),
    )

    wanted = set(selected)
    summary = []
    for scenario_id, goal, expected, setup, extra, judge in scenarios:
        if wanted and scenario_id not in wanted:
            continue
        project, memory = scenario_dir(scenario_id)
        setup(project)
        print(f"RUN {scenario_id}", flush=True)
        started = time.time()
        try:
            report = run_cli(goal, project, memory, extra)
            result, evidence = judge(report, project)
        except Exception as exc:  # noqa: BLE001
            report = {
                "started_at": now(),
                "finished_at": now(),
                "exit_code": None,
                "json": None,
                "stdout": "",
                "stderr": str(exc),
            }
            result, evidence = "FAIL", str(exc)
        item = record(scenario_id, goal, expected, report, result, evidence)
        item["elapsed_s"] = round(time.time() - started, 3)
        summary.append(item)

    (OUT / "summary.json").write_text(json.dumps(summary, ensure_ascii=False, indent=2), encoding="utf-8")
    failed = [item["scenario_id"] for item in summary if item["result"] != "PASS"]
    print(json.dumps({"total": len(summary), "failed": failed}, ensure_ascii=False), flush=True)
    return 1 if failed else 0


if __name__ == "__main__":
    raise SystemExit(main(sys.argv[1:]))
