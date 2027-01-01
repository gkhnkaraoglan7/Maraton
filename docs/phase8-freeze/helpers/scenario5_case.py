#!/usr/bin/env python3
"""Replay helper for frozen Phase 8 Scenario 5 checks. Not a product test."""
import json
import os
import sqlite3
import sys
from pathlib import Path

repo = Path(os.environ.get("MARATON_ROOT", Path(__file__).resolve().parents[3]))
sys.path.insert(0, str(repo / "src"))
from maraton.verify.engine import VerificationEngine
from maraton.verify.models import VerificationRequest, VerificationRule

root = Path(sys.argv[1])
mode = sys.argv[2]
window = sys.argv[3]
os.environ["MARATON_PROJECT_ROOT"] = str(root.resolve())
lib = repo / "rust/target/debug/libmaraton_verify_ffi.so"
con = sqlite3.connect(root / "evidence/index/maraton_evidence.sqlite3")
row = con.execute(
    "select evidence_id, task_id, collected_at, content, content_ref, content_hash, metadata_json, collector_id, provenance from evidence"
).fetchone()
con.close()
(
    evidence_id,
    task_id,
    collected_at,
    content,
    content_ref,
    content_hash,
    metadata_json,
    collector_id,
    provenance,
) = row
engine = VerificationEngine.open(root, library=lib)
print("CLIENT", engine._client is not None)
print("COLLECTOR_ID", collector_id)
print("PROVENANCE", provenance)
print("CONTENT_REF", content_ref)
print("COLLECTED_AT", collected_at)
if mode == "model":
    fake = {
        "evidence_id": "ev-model-fake",
        "task_id": task_id,
        "evidence_type": "gui_state",
        "source": "model",
        "collected_at": collected_at,
        "content": content,
        "content_ref": content_ref,
        "content_hash": content_hash,
        "metadata": json.loads(metadata_json),
        "collector_id": "model-self-report",
        "integrity_status": "intact",
    }
    try:
        engine.ingest_evidence(fake)
        print("MODEL_INGEST unexpected_success")
    except Exception as exc:
        print("MODEL_INGEST", type(exc).__name__ + ":", exc)
verify_task = "task-other-live" if mode == "other-task" else task_id
result = engine.verify(
    VerificationRequest(
        task_id=verify_task,
        expected_result="pencere",
        actual_result="model tamam dedi",
        evidence_ids=[evidence_id],
        rules=[VerificationRule.gui_state(expected_window=window)],
    )
)
print(
    json.dumps(
        {
            "mode": mode,
            "task_id": verify_task,
            "source_task_id": task_id,
            "evidence_id": evidence_id,
            "status": result.status.value,
            "verified_success": result.verified_success,
            "reason": result.reason,
        },
        ensure_ascii=False,
    )
)
