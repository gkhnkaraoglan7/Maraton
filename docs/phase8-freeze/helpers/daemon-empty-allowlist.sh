#!/bin/bash
# Frozen Phase 8 independent retest helper. Temporarily starts the installed
# collector without --allow-uid, records fail-closed refusal, then restores the unit.
set -euo pipefail

if [[ "$(id -u)" -ne 0 ]]; then
  echo "root gerekli" >&2
  exit 1
fi

OUT="${1:-/tmp/p8-independent-retest}"
UNIT=/etc/systemd/system/maraton-gui-collector.service
BACKUP="$OUT/maraton-gui-collector.service.bak"
LOG="$OUT/daemon-empty-allowlist.log"

mkdir -p "$OUT"
exec > >(tee "$LOG") 2>&1

echo "DAEMON_EMPTY_START $(date --iso-8601=seconds)"
echo "ROOT_EUID=$(id -u)"
cp -a "$UNIT" "$BACKUP"
echo "UNIT_HASH_BEFORE=$(sha256sum "$UNIT" | awk '{print $1}')"
echo "BIN_HASH=$(sha256sum /usr/local/bin/maraton-gui-collector | awk '{print $1}')"
systemctl show maraton-gui-collector.service -p MainPID -p ExecStart -p ActiveState --no-pager

restore() {
  echo "RESTORE_START $(date --iso-8601=seconds)"
  cp -a "$BACKUP" "$UNIT"
  systemctl daemon-reload
  systemctl restart maraton-gui-collector.service
  sleep 0.5
  systemctl is-active maraton-gui-collector.service
  systemctl show maraton-gui-collector.service -p MainPID -p ExecStart -p ActiveState --no-pager
  echo "UNIT_HASH_AFTER=$(sha256sum "$UNIT" | awk '{print $1}')"
}
trap restore EXIT

python3 - <<'PY'
from pathlib import Path
src = Path("/etc/systemd/system/maraton-gui-collector.service")
text = src.read_text()
lines = []
for line in text.splitlines(True):
    if "--allow-uid" in line:
        continue
    lines.append(line)
Path("/etc/systemd/system/maraton-gui-collector.service").write_text("".join(lines))
print("UNIT_REWRITTEN_WITHOUT_ALLOW_UID")
print(Path("/etc/systemd/system/maraton-gui-collector.service").read_text())
PY

systemctl daemon-reload
set +e
systemctl restart maraton-gui-collector.service
RESTART_EXIT=$?
set -e
echo "RESTART_EXIT=$RESTART_EXIT"
sleep 1
echo "ACTIVE_STATE=$(systemctl is-active maraton-gui-collector.service || true)"
systemctl show maraton-gui-collector.service -p MainPID -p ExecStart -p ActiveState -p Result -p ExecMainStatus -p NRestarts --no-pager
echo "=== journal ==="
journalctl -u maraton-gui-collector.service -n 30 --no-pager
echo "=== socket ==="
if [[ -S /run/maraton-gui-collector/collector.sock ]]; then
  echo SOCKET_PRESENT
  ls -l /run/maraton-gui-collector/collector.sock
else
  echo SOCKET_ABSENT
fi

STATE="$(systemctl is-active maraton-gui-collector.service || true)"
if [[ "$STATE" == "active" ]]; then
  echo "FAIL: daemon boş allowlist ile active kaldı" >&2
  exit 1
fi
if ! journalctl -u maraton-gui-collector.service -n 50 --no-pager | grep -q "en az bir --allow-uid gerekli"; then
  echo "FAIL: journal boş allowlist reddini göstermiyor" >&2
  exit 1
fi
echo "DAEMON_EMPTY_REFUSED $(date --iso-8601=seconds)"
