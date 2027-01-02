"""Faz 0 tekrarlanabilir ortam envanteri.

Bu betik ölçüm yapar. Görev kararı, politika veya araç yürütmesi vermez.
Üretim Python yolu `src/maraton` bu ölçümü import etmez.
"""

from __future__ import annotations

import json
import os
import platform
import subprocess
import urllib.error
import urllib.request
from pathlib import Path
from typing import Any

GGUF_PATH = Path(
    "/home/gokhan/.local/share/maraton/models/Qwen3.5-9B/Qwen3.5-9B-Q4_K_M.gguf"
)
MODEL_URL = "http://127.0.0.1:8080/v1/models"


def required_inventory_fields() -> tuple[str, ...]:
    return (
        "hostname",
        "os",
        "kernel",
        "arch",
        "cpu",
        "ram_kb",
        "swap_kb",
        "gpu_name",
        "gpu_memory",
        "gpu_driver",
        "disk",
        "python",
        "rustc",
        "cargo",
        "firefox",
        "geckodriver",
        "gguf_path",
        "model_id",
        "model_ftype",
    )


def measure_inventory() -> dict[str, Any]:
    gpu_name, gpu_memory, gpu_driver = _gpu()
    model_id, model_ftype = _model()
    rustc = _cmd(["rustc", "--version"]).split()
    cargo = _cmd(["cargo", "--version"]).split()
    geckodriver = _cmd(["geckodriver", "--version"]).splitlines()[0].split()
    return {
        "hostname": platform.node(),
        "os": _cmd(["lsb_release", "-ds"]).strip('"'),
        "kernel": platform.release(),
        "arch": platform.machine().replace("x86_64", "x86-64"),
        "cpu": _cpu(),
        "ram_kb": _meminfo("MemTotal"),
        "swap_kb": _meminfo("SwapTotal"),
        "gpu_name": gpu_name,
        "gpu_memory": gpu_memory,
        "gpu_driver": gpu_driver,
        "disk": _disk(),
        "python": platform.python_version(),
        "rustc": rustc[1] if len(rustc) > 1 else rustc[0],
        "cargo": cargo[1] if len(cargo) > 1 else cargo[0],
        "firefox": _cmd(["firefox", "--version"]).replace("Mozilla ", ""),
        "geckodriver": geckodriver[1] if len(geckodriver) > 1 else geckodriver[0],
        "gguf_path": str(GGUF_PATH),
        "gguf_exists": GGUF_PATH.is_file(),
        "model_id": model_id,
        "model_ftype": model_ftype,
        "model_url": MODEL_URL,
    }


def _cmd(argv: list[str]) -> str:
    completed = subprocess.run(
        argv,
        check=True,
        capture_output=True,
        text=True,
        env={**os.environ, "LC_ALL": "C"},
    )
    return completed.stdout.strip()


def _cpu() -> str:
    for line in _cmd(["lscpu"]).splitlines():
        if line.lower().startswith("model name:"):
            return line.split(":", 1)[1].strip()
    raise RuntimeError("CPU model name ölçülemedi")


def _meminfo(key: str) -> str:
    for line in Path("/proc/meminfo").read_text(encoding="utf-8").splitlines():
        if line.startswith(f"{key}:"):
            return line.split()[1]
    raise RuntimeError(f"{key} ölçülemedi")


def _gpu() -> tuple[str, str, str]:
    raw = _cmd(
        [
            "nvidia-smi",
            "--query-gpu=name,memory.total,driver_version",
            "--format=csv,noheader",
        ]
    )
    name, memory, driver = [part.strip() for part in raw.split(",")]
    return name, memory, driver


def _disk() -> str:
    raw = _cmd(["df", "-h", "/"])
    parts = raw.splitlines()[1].split()
    return f"{parts[0]} {parts[1]}"


def _model() -> tuple[str, str]:
    try:
        with urllib.request.urlopen(MODEL_URL, timeout=5) as response:
            payload = json.loads(response.read().decode("utf-8"))
    except (urllib.error.URLError, TimeoutError, json.JSONDecodeError) as exc:
        raise RuntimeError(f"yerel model ölçülemedi: {exc}") from exc
    data = payload.get("data") or []
    if not data:
        raise RuntimeError("yerel model listesi boş")
    item = data[0]
    model_id = str(item.get("id") or "")
    ftype = str(((item.get("meta") or {}).get("ftype")) or "")
    if not model_id or not ftype:
        raise RuntimeError("yerel model kimliği veya ftype eksik")
    return model_id, ftype


if __name__ == "__main__":
    print(json.dumps(measure_inventory(), ensure_ascii=False, indent=2))
