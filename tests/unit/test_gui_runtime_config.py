from __future__ import annotations

import os
import stat
import subprocess
import sys
import tomllib
from pathlib import Path

REPO_ROOT = Path(__file__).resolve().parents[2]
UPDATER = REPO_ROOT / "deploy" / "update-gui-runtime-config.py"
TRACKED_CONFIG = REPO_ROOT / "config" / "maraton.toml"


def test_tracked_maraton_toml_contains_no_host_uids() -> None:
    data = tomllib.loads(TRACKED_CONFIG.read_text(encoding="utf-8"))
    gui = data.get("gui", {})
    assert "collector_uid" not in gui
    assert "broker_uid" not in gui


def test_updater_creates_0600_file_in_0700_dir_without_touching_repo(tmp_path: Path) -> None:
    before = TRACKED_CONFIG.read_bytes()
    target = tmp_path / "maraton" / "gui-runtime.toml"
    result = subprocess.run(
        [
            sys.executable,
            str(UPDATER),
            "--config-path",
            str(target),
            "--set",
            "collector_socket=/run/maraton-gui-collector/collector.sock",
            "--set",
            "collector_uid=994",
        ],
        check=True,
        capture_output=True,
        text=True,
    )
    assert result.stdout.strip() == str(target)
    assert TRACKED_CONFIG.read_bytes() == before
    assert stat.S_IMODE(os.lstat(target.parent).st_mode) == 0o700
    assert stat.S_IMODE(os.lstat(target).st_mode) == 0o600
    parsed = tomllib.loads(target.read_text(encoding="utf-8"))
    assert parsed["gui"]["collector_uid"] == 994
    assert parsed["gui"]["collector_socket"] == "/run/maraton-gui-collector/collector.sock"


def test_collector_and_broker_updates_preserve_each_others_fields(tmp_path: Path) -> None:
    target = tmp_path / "maraton" / "gui-runtime.toml"
    subprocess.run(
        [
            sys.executable,
            str(UPDATER),
            "--config-path",
            str(target),
            "--set",
            "collector_socket=/run/maraton-gui-collector/collector.sock",
            "--set",
            "collector_uid=994",
            "--set",
            "observation_timeout_ms=25000",
        ],
        check=True,
    )
    subprocess.run(
        [
            sys.executable,
            str(UPDATER),
            "--config-path",
            str(target),
            "--set",
            "broker_socket=/run/user/1000/maraton-portal-broker/broker.sock",
            "--set",
            "broker_uid=1000",
        ],
        check=True,
    )
    parsed = tomllib.loads(target.read_text(encoding="utf-8"))
    assert parsed["gui"]["collector_uid"] == 994
    assert parsed["gui"]["collector_socket"] == "/run/maraton-gui-collector/collector.sock"
    assert parsed["gui"]["observation_timeout_ms"] == 25000
    assert parsed["gui"]["broker_uid"] == 1000
    assert parsed["gui"]["broker_socket"] == "/run/user/1000/maraton-portal-broker/broker.sock"


def test_updater_rejects_symlink_target_and_invalid_uid(tmp_path: Path) -> None:
    real = tmp_path / "real.toml"
    real.write_text("[gui]\ncollector_uid = 994\n", encoding="utf-8")
    link = tmp_path / "gui-runtime.toml"
    link.symlink_to(real)
    proc = subprocess.run(
        [
            sys.executable,
            str(UPDATER),
            "--config-path",
            str(link),
            "--set",
            "broker_uid=1000",
        ],
        capture_output=True,
        text=True,
    )
    assert proc.returncode != 0
    assert "collector_uid = 994" in real.read_text(encoding="utf-8")

    bad_target = tmp_path / "bad.toml"
    proc_bad = subprocess.run(
        [
            sys.executable,
            str(UPDATER),
            "--config-path",
            str(bad_target),
            "--set",
            "collector_uid=not-a-uid",
        ],
        capture_output=True,
        text=True,
    )
    assert proc_bad.returncode != 0
    assert not bad_target.exists()


def test_installers_do_not_modify_tracked_maraton_toml() -> None:
    collector_script = (REPO_ROOT / "deploy" / "install-gui-collector.sh").read_text(encoding="utf-8")
    broker_script = (REPO_ROOT / "deploy" / "install-gui-portal-broker.sh").read_text(encoding="utf-8")
    assert "update-gui-runtime-config.py" in collector_script
    assert "update-gui-runtime-config.py" in broker_script
    assert "CONFIG_PATH=\"${REPO_ROOT}/config/maraton.toml\"" not in broker_script
    assert "python3 - \"${REPO_ROOT}/config/maraton.toml\"" not in collector_script
