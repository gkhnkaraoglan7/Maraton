#!/usr/bin/env bash
set -euo pipefail

RUNTIME_DIR="${XDG_RUNTIME_DIR:-}"
if [[ -z "${RUNTIME_DIR}" ]]; then
    exit 0
fi
SOCKET="${RUNTIME_DIR}/maraton-portal-broker/broker.sock"
python3 - "${SOCKET}" <<'PY'
import os, stat, sys
path = sys.argv[1]
try:
    meta = os.lstat(path)
except FileNotFoundError:
    raise SystemExit(0)
if stat.S_ISLNK(meta.st_mode) or not stat.S_ISSOCK(meta.st_mode) or meta.st_uid != os.getuid():
    raise SystemExit("stale broker socket güvenilir değil; silinmedi")
os.unlink(path)
PY
