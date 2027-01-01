#!/usr/bin/env bash
set -euo pipefail

# Installs the separate-UID GUI Evidence Collector daemon (`maraton-gui-collector`).
# Run with sudo as the host administrator:
#   sudo ./deploy/install-gui-collector.sh <allowed-client-username>
#
# After installation:
#   export MARATON_GUI_COLLECTOR_SOCKET=/run/maraton-gui-collector/collector.sock
#   export MARATON_GUI_COLLECTOR_UID=$(id -u maraton-collector)

if [[ "$(id -u)" -ne 0 ]]; then
    echo "Bu betik root (sudo) olarak çalıştırılmalıdır." >&2
    exit 1
fi

CLIENT_USER="${1:-${SUDO_USER:-}}"
if [[ -z "${CLIENT_USER}" ]]; then
    echo "Kullanım: sudo $0 <istemci-kullanici-adi>" >&2
    exit 64
fi

CLIENT_UID="$(id -u "${CLIENT_USER}")"
SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "${SCRIPT_DIR}/.." && pwd)"
BIN_SRC="${REPO_ROOT}/rust/target/release/maraton-gui-collector"
if [[ ! -x "${BIN_SRC}" ]]; then
    BIN_SRC="${REPO_ROOT}/rust/target/debug/maraton-gui-collector"
fi
if [[ ! -x "${BIN_SRC}" ]]; then
    echo "Önce ikiliyi derleyin: cargo build --manifest-path rust/Cargo.toml -p maraton-verification --bin maraton-gui-collector --release" >&2
    exit 1
fi

if ! id -u maraton-collector >/dev/null 2>&1; then
    useradd --system --no-create-home --shell /usr/sbin/nologin --user-group maraton-collector
fi
usermod -aG maraton-collector "${CLIENT_USER}"

install -m 0755 -o root -g root "${BIN_SRC}" /usr/local/bin/maraton-gui-collector
install -d -m 0700 -o maraton-collector -g maraton-collector /var/lib/maraton-gui-collector

sed "s/__ALLOWED_UID__/${CLIENT_UID}/g" "${SCRIPT_DIR}/maraton-gui-collector.service" \
    > /etc/systemd/system/maraton-gui-collector.service
chmod 0644 /etc/systemd/system/maraton-gui-collector.service

systemctl daemon-reload
systemctl enable maraton-gui-collector.service
systemctl restart maraton-gui-collector.service
systemctl --no-pager status maraton-gui-collector.service

COLLECTOR_UID="$(id -u maraton-collector)"
python3 - "${REPO_ROOT}/config/maraton.toml" "${COLLECTOR_UID}" <<'PY'
import pathlib, re, sys
path = pathlib.Path(sys.argv[1])
value = sys.argv[2]
text = path.read_text()
pattern = re.compile(r"^collector_uid\s*=.*$", re.M)
line = f"collector_uid = {value}"
if pattern.search(text):
    text = pattern.sub(line, text)
elif "[gui]" in text:
    text = text.replace("[gui]\n", f"[gui]\n{line}\n", 1)
else:
    raise SystemExit("config/maraton.toml içinde [gui] bölümü yok")
path.write_text(text)
PY
echo ""
echo "Kurulum tamamlandı."
echo "Yapılandırma: collector_uid=${COLLECTOR_UID} config/maraton.toml içine yazıldı."
echo "Ortam değişkenleri:"
echo "  export MARATON_GUI_COLLECTOR_SOCKET=/run/maraton-gui-collector/collector.sock"
echo "  export MARATON_GUI_COLLECTOR_UID=${COLLECTOR_UID}"
echo "Not: '${CLIENT_USER}' grubunun aktif olması için yeni oturum açın veya 'newgrp maraton-collector' çalıştırın."
