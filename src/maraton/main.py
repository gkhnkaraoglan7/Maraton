"""MARATON üretim giriş noktası.

Python karar vermez. Görev yürütme Rust Core ve yerel Qwen3.5-9B üzerinden yapılır.
"""

from __future__ import annotations

import ctypes
import sys
from pathlib import Path


def _repo_root() -> Path:
    return Path(__file__).resolve().parents[2]


def _core_binary() -> Path | None:
    root = _repo_root()
    for candidate in (
        root / "rust" / "target" / "release" / "maraton",
        root / "rust" / "target" / "debug" / "maraton",
    ):
        if candidate.is_file():
            return candidate
    return None


def main(argv: list[str] | None = None) -> int:
    args = list(sys.argv[1:] if argv is None else argv)
    binary = _core_binary()
    if binary is None:
        print(
            "ModelUnavailable: Rust Core CLI bulunamadı. "
            "Önce `cd rust && cargo build -p maraton-core --bin maraton` çalıştırın.",
            file=sys.stderr,
        )
        return 2
    encoded = [str(binary).encode(), *[item.encode() for item in args]]
    argv_c = (ctypes.c_char_p * (len(encoded) + 1))()
    for index, item in enumerate(encoded):
        argv_c[index] = item
    argv_c[len(encoded)] = None
    libc = ctypes.CDLL("libc.so.6", use_errno=True)
    libc.execv(str(binary).encode(), argv_c)
    err = ctypes.get_errno()
    print(f"ModelUnavailable: Rust Core başlatılamadı: errno={err}", file=sys.stderr)
    return 2


if __name__ == "__main__":
    raise SystemExit(main())
