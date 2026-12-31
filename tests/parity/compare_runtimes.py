"""Python/Rust parite ve performans karşılaştırması.

Gerçek kullanıcı veritabanına yazmaz. Geçici dizin kullanır.
"""

from __future__ import annotations

import json
import os
import resource
import statistics
import subprocess
import sys
import tempfile
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
SRC = ROOT / "src"
RUST_BIN = ROOT / "rust" / "target" / "debug" / "maraton-parity"

sys.path.insert(0, str(ROOT))
sys.path.insert(0, str(SRC))

from maraton.memory.engine import MemoryEngine
from maraton.policy.approval import hash_arguments
from maraton.policy.config_loader import load_policy_config
from maraton.policy.engine import PolicyEngine
from maraton.policy.models import CallContext
from maraton.tools.schema_validator import validate_instance
from tests.helpers import OBJECT_SCHEMA, make_registry_with_tool


def rss_kb() -> int:
    return int(resource.getrusage(resource.RUSAGE_SELF).ru_maxrss)


def percentile(values: list[float], pct: float) -> float:
    ordered = sorted(values)
    index = round((len(ordered) - 1) * pct)
    return ordered[index]


def summarize(samples: list[float]) -> dict[str, float | int]:
    return {
        "avg_ms": statistics.fmean(samples),
        "p50_ms": percentile(samples, 0.50),
        "p95_ms": percentile(samples, 0.95),
        "count": len(samples),
    }


def python_bench(root: Path, n: int = 200) -> dict:
    engine = MemoryEngine(root=root / "py-bench")
    insert_samples: list[float] = []
    for index in range(n):
        start = time.perf_counter()
        engine.create_memory(
            category="user",
            title=f"bench {index}",
            content="bench content paritytoken",
            tags=("bench",),
            source="bench",
            memory_id=f"mem-bench-{index}",
        )
        insert_samples.append((time.perf_counter() - start) * 1000)
    lookup_samples: list[float] = []
    for index in range(n):
        start = time.perf_counter()
        engine.get_memory(f"mem-bench-{index}", touch=False)
        lookup_samples.append((time.perf_counter() - start) * 1000)
    search_samples: list[float] = []
    for _ in range(n):
        start = time.perf_counter()
        engine.search_memory("paritytoken", category="user")
        search_samples.append((time.perf_counter() - start) * 1000)
    policy = PolicyEngine(load_policy_config())
    registry = make_registry_with_tool()
    tool = registry.get("observe.status")
    policy_samples: list[float] = []
    for _ in range(n):
        start = time.perf_counter()
        policy.evaluate(
            tool_id=tool.tool_id,
            tool=tool,
            context=CallContext(granted_permissions=frozenset({"observe"})),
        )
        policy_samples.append((time.perf_counter() - start) * 1000)
    schema_samples: list[float] = []
    for _ in range(n):
        start = time.perf_counter()
        validate_instance({"path": "readme"}, OBJECT_SCHEMA)
        schema_samples.append((time.perf_counter() - start) * 1000)
    registry_samples: list[float] = []
    for _ in range(n):
        start = time.perf_counter()
        registry.get("observe.status")
        registry_samples.append((time.perf_counter() - start) * 1000)
    engine.close()
    return {
        "runtime": "python",
        "ops": n,
        "rss_kb": rss_kb(),
        "insert": summarize(insert_samples),
        "lookup": summarize(lookup_samples),
        "fts5": summarize(search_samples),
        "policy": summarize(policy_samples),
        "schema": summarize(schema_samples),
        "registry": summarize(registry_samples),
    }


def python_write_for_rust(root: Path) -> None:
    engine = MemoryEngine(root=root / "shared")
    engine.create_memory(
        category="user",
        title="parity",
        content="paritytoken kayit",
        tags=("parity",),
        memory_id="mem-parity-1",
    )
    engine.close()


def main() -> int:
    if not RUST_BIN.exists():
        raise SystemExit(f"Rust parity binary yok: {RUST_BIN}")
    work = Path(tempfile.mkdtemp(prefix="maraton-parity-"))
    python_write_for_rust(work)
    rust_read = subprocess.check_output(
        [str(RUST_BIN), "memory-roundtrip", str(work / "shared")],
        text=True,
    )
    rust_policy = json.loads(subprocess.check_output([str(RUST_BIN), "policy"], text=True))
    rust_schema = json.loads(subprocess.check_output([str(RUST_BIN), "schema"], text=True))
    rust_registry = json.loads(subprocess.check_output([str(RUST_BIN), "registry"], text=True))
    py_policy = PolicyEngine(load_policy_config()).evaluate(
        tool_id="missing.tool",
        tool=None,
        context=CallContext(granted_permissions=frozenset()),
    )
    py_hash = hash_arguments({"path": "a.txt"})
    rust_hash = None
    try:
        from maraton.policy import hash_arguments as _
    except Exception:
        pass
    rust_bench = json.loads(
        subprocess.check_output(
            [str(RUST_BIN), "bench", str(work / "rust-bench")],
            text=True,
        )
    )
    python_bench_result = python_bench(work)
    report = {
        "python_policy_unknown": {
            "decision": py_policy.decision.value,
            "reason": py_policy.reason,
            "policy_version": py_policy.policy_version,
        },
        "rust_policy_unknown": rust_policy,
        "policy_reason_match": py_policy.reason == rust_policy["unknown_reason"],
        "policy_decision_match": py_policy.decision.value == rust_policy["unknown_decision"],
        "policy_version_match": py_policy.policy_version == rust_policy["policy_version"],
        "python_approval_hash": py_hash,
        "rust_approval_hash": rust_policy.get("approval_hash"),
        "approval_hash_match": py_hash == rust_policy.get("approval_hash"),
        "schema_rust": rust_schema,
        "registry_rust": rust_registry,
        "rust_read_python_db": json.loads(rust_read),
        "python_bench": python_bench_result,
        "rust_bench": rust_bench,
        "workdir": str(work),
        "user_db_touched": False,
    }
    print(json.dumps(report, indent=2, ensure_ascii=True))
    matches = [
        report["policy_reason_match"],
        report["policy_decision_match"],
        report["policy_version_match"],
        report["approval_hash_match"],
        report["rust_read_python_db"].get("content") == "paritytoken kayit",
        report["rust_read_python_db"].get("fts_hits") == 1,
        rust_schema.get("valid") is True,
        rust_registry.get("tool_id") == "observe.status",
    ]
    return 0 if all(matches) else 1


if __name__ == "__main__":
    raise SystemExit(main())
