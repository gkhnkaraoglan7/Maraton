#!/usr/bin/env bash
set -euo pipefail

# Installs the session-UID GUI portal broker as a systemd --user service.
# Run as the graphical session user, not as a root system service:
#   ./deploy/install-gui-portal-broker.sh
# Uninstall:
#   ./deploy/install-gui-portal-broker.sh --uninstall

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "${SCRIPT_DIR}/.." && pwd)"
UNIT_SRC="${SCRIPT_DIR}/maraton-gui-portal-broker.service"
UNIT_DIR="${XDG_CONFIG_HOME:-${HOME}/.config}/systemd/user"
UNIT_DST="${UNIT_DIR}/maraton-gui-portal-broker.service"
BIN_DIR="${HOME}/.local/bin"
BIN_DST="${BIN_DIR}/maraton-gui-portal-broker"
CONFIG_PATH="${REPO_ROOT}/config/maraton.toml"
RUNTIME_DIR="${XDG_RUNTIME_DIR:-}"
SOCKET="${RUNTIME_DIR}/maraton-portal-broker/broker.sock"

write_gui_uid() {
    local key="$1"
    local value="$2"
    python3 - "$CONFIG_PATH" "$key" "$value" <<'PY'
import pathlib, re, sys
path = pathlib.Path(sys.argv[1])
key = sys.argv[2]
value = sys.argv[3]
text = path.read_text()
pattern = re.compile(rf"^{re.escape(key)}\s*=.*$", re.M)
line = f"{key} = {value}"
if pattern.search(text):
    text = pattern.sub(line, text)
elif "[gui]" in text:
    text = text.replace("[gui]\n", f"[gui]\n{line}\n", 1)
else:
    raise SystemExit("config/maraton.toml içinde [gui] bölümü yok")
path.write_text(text)
PY
}

if [[ "${1:-}" == "--uninstall" ]]; then
    systemctl --user disable --now maraton-gui-portal-broker.service >/dev/null 2>&1 || true
    rm -f "${UNIT_DST}"
    systemctl --user daemon-reload
    if [[ -n "${RUNTIME_DIR}" ]]; then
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
    fi
    echo "Portal broker kullanıcı servisi kaldırıldı."
    exit 0
fi

if [[ "$(id -u)" -eq 0 ]]; then
    echo "Portal broker root/system servisi olarak kurulamaz; grafik oturum kullanıcısıyla çalıştırın." >&2
    exit 1
fi

if [[ -z "${RUNTIME_DIR}" ]]; then
    echo "XDG_RUNTIME_DIR yok; portal broker kurulumu fail-closed." >&2
    exit 1
fi

if [[ -z "${WAYLAND_DISPLAY:-}" && -z "${DISPLAY:-}" ]]; then
    echo "GUI oturumu yok; portal broker kurulumu fail-closed." >&2
    exit 1
fi

if [[ -z "${DBUS_SESSION_BUS_ADDRESS:-}" ]]; then
    echo "DBUS_SESSION_BUS_ADDRESS yok; portal broker kurulumu fail-closed." >&2
    exit 1
fi

BIN_SRC="${REPO_ROOT}/rust/target/release/maraton-gui-portal-broker"
if [[ ! -x "${BIN_SRC}" ]]; then
    BIN_SRC="${REPO_ROOT}/rust/target/debug/maraton-gui-portal-broker"
fi
if [[ ! -x "${BIN_SRC}" ]]; then
    echo "Önce ikiliyi derleyin: cargo build --manifest-path rust/Cargo.toml -p maraton-verification --bin maraton-gui-portal-broker" >&2
    exit 1
fi

install -d -m 0755 "${BIN_DIR}"
install -m 0755 "${BIN_SRC}" "${BIN_DST}"
install -d -m 0700 "${UNIT_DIR}"
chmod 0755 "${SCRIPT_DIR}/cleanup-gui-portal-broker-socket.sh"
sed "s|__CLEANUP_SCRIPT__|${SCRIPT_DIR}/cleanup-gui-portal-broker-socket.sh|g" "${UNIT_SRC}" > "${UNIT_DST}"
chmod 0644 "${UNIT_DST}"

systemctl --user import-environment \
    WAYLAND_DISPLAY DISPLAY XDG_CURRENT_DESKTOP XDG_RUNTIME_DIR \
    DBUS_SESSION_BUS_ADDRESS XDG_SESSION_TYPE || true
systemctl --user daemon-reload
systemctl --user enable --now maraton-gui-portal-broker.service
systemctl --user --no-pager --full status maraton-gui-portal-broker.service

if [[ ! -S "${SOCKET}" ]]; then
    echo "Broker socket oluşmadı: ${SOCKET}" >&2
    exit 1
fi

SOCKET_MODE="$(stat -c '%a' "${SOCKET}")"
DIR_MODE="$(stat -c '%a' "$(dirname "${SOCKET}")")"
if [[ "${SOCKET_MODE}" != "600" ]]; then
    echo "Broker socket izni 0600 değil: ${SOCKET_MODE}" >&2
    exit 1
fi
if [[ "${DIR_MODE}" != "700" ]]; then
    echo "Broker socket dizini 0700 değil: ${DIR_MODE}" >&2
    exit 1
fi

write_gui_uid "broker_uid" "$(id -u)"
echo "Portal broker kullanıcı servisi kuruldu: ${SOCKET}"
echo "Yapılandırma: broker_uid=$(id -u) config/maraton.toml içine yazıldı."
