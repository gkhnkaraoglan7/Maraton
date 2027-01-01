from __future__ import annotations

import os
import stat
import subprocess
import sys
import tomllib
from pathlib import Path

import pytest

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


def _run_updater(target: Path, *sets: str) -> subprocess.CompletedProcess[str]:
    cmd = [sys.executable, str(UPDATER), "--config-path", str(target)]
    for item in sets:
        cmd.extend(["--set", item])
    return subprocess.run(cmd, capture_output=True, text=True)


def test_concurrent_collector_and_broker_updates_preserve_both(tmp_path: Path) -> None:
    target = tmp_path / "maraton" / "gui-runtime.toml"
    seed = _run_updater(
        target,
        "observation_timeout_ms=25000",
        "screenshot_byte_limit=16777216",
    )
    assert seed.returncode == 0, seed.stderr

    for round_id in range(8):
        collector = subprocess.Popen(
            [
                sys.executable,
                str(UPDATER),
                "--config-path",
                str(target),
                "--set",
                f"collector_socket=/run/maraton-gui-collector/collector-{round_id}.sock",
                "--set",
                "collector_uid=994",
            ],
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            text=True,
        )
        broker = subprocess.Popen(
            [
                sys.executable,
                str(UPDATER),
                "--config-path",
                str(target),
                "--set",
                f"broker_socket=/run/user/1000/maraton-portal-broker/broker-{round_id}.sock",
                "--set",
                "broker_uid=1000",
            ],
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            text=True,
        )
        collector_out, collector_err = collector.communicate(timeout=15)
        broker_out, broker_err = broker.communicate(timeout=15)
        assert collector.returncode == 0, collector_err or collector_out
        assert broker.returncode == 0, broker_err or broker_out
        parsed_round = tomllib.loads(target.read_text(encoding="utf-8"))
        gui_round = parsed_round["gui"]
        assert gui_round["collector_uid"] == 994
        assert gui_round["broker_uid"] == 1000
        assert "collector_socket" in gui_round
        assert "broker_socket" in gui_round

    parsed = tomllib.loads(target.read_text(encoding="utf-8"))
    gui = parsed["gui"]
    assert gui["collector_uid"] == 994
    assert gui["collector_socket"].startswith("/run/maraton-gui-collector/collector-")
    assert gui["broker_uid"] == 1000
    assert gui["broker_socket"].startswith("/run/user/1000/maraton-portal-broker/broker-")
    assert gui["observation_timeout_ms"] == 25000
    assert gui["screenshot_byte_limit"] == 16777216
    assert stat.S_IMODE(os.lstat(target).st_mode) == 0o600
    assert stat.S_IMODE(os.lstat(target.parent).st_mode) == 0o700


def test_updater_lock_file_is_private_and_owned(tmp_path: Path) -> None:
    target = tmp_path / "maraton" / "gui-runtime.toml"
    result = _run_updater(target, "collector_uid=994")
    assert result.returncode == 0, result.stderr
    lock = target.parent / ".gui-runtime.lock"
    meta = os.lstat(lock)
    assert stat.S_ISREG(meta.st_mode)
    assert not stat.S_ISLNK(meta.st_mode)
    assert meta.st_uid == os.geteuid()
    assert stat.S_IMODE(meta.st_mode) == 0o600


def test_updater_rejects_symlink_lock(tmp_path: Path) -> None:
    target = tmp_path / "maraton" / "gui-runtime.toml"
    target.parent.mkdir(mode=0o700)
    os.chmod(target.parent, 0o700)
    real = tmp_path / "real.lock"
    real.write_text("lock\n", encoding="utf-8")
    os.chmod(real, 0o600)
    (target.parent / ".gui-runtime.lock").symlink_to(real)
    result = _run_updater(target, "broker_uid=1000")
    assert result.returncode != 0
    assert not target.exists()


def test_updater_rejects_insecure_lock_mode(tmp_path: Path) -> None:
    target = tmp_path / "maraton" / "gui-runtime.toml"
    seed = _run_updater(target, "collector_uid=994")
    assert seed.returncode == 0, seed.stderr
    lock = target.parent / ".gui-runtime.lock"
    os.chmod(lock, 0o644)
    result = _run_updater(target, "broker_uid=1000")
    assert result.returncode != 0
    parsed = tomllib.loads(target.read_text(encoding="utf-8"))
    assert parsed["gui"]["collector_uid"] == 994
    assert "broker_uid" not in parsed["gui"]


def test_updater_releases_lock_after_error(tmp_path: Path) -> None:
    target = tmp_path / "maraton" / "gui-runtime.toml"
    seed = _run_updater(target, "collector_uid=994")
    assert seed.returncode == 0, seed.stderr
    target.write_text("this is not toml [\n", encoding="utf-8")
    os.chmod(target, 0o600)
    failed = _run_updater(target, "broker_uid=1000")
    assert failed.returncode != 0
    target.write_text("[gui]\ncollector_uid = 994\n", encoding="utf-8")
    os.chmod(target, 0o600)
    recovered = _run_updater(target, "broker_uid=1000")
    assert recovered.returncode == 0, recovered.stderr
    parsed = tomllib.loads(target.read_text(encoding="utf-8"))
    assert parsed["gui"]["collector_uid"] == 994
    assert parsed["gui"]["broker_uid"] == 1000


@pytest.mark.skipif(os.geteuid() != 0, reason="lock sahipliği değişimi root gerektirir")
def test_updater_rejects_wrong_lock_owner(tmp_path: Path) -> None:
    target = tmp_path / "maraton" / "gui-runtime.toml"
    seed = _run_updater(target, "collector_uid=994")
    assert seed.returncode == 0, seed.stderr
    lock = target.parent / ".gui-runtime.lock"
    os.chown(lock, 65534, 65534)
    result = _run_updater(target, "broker_uid=1000")
    assert result.returncode != 0


def test_updater_preserves_unknown_keys_types_comments_and_nested_tables(tmp_path: Path) -> None:
    target = tmp_path / "maraton" / "gui-runtime.toml"
    target.parent.mkdir(mode=0o700)
    os.chmod(target.parent, 0o700)
    original = (
        "# user comment kept\n"
        "[gui]\n"
        "collector_uid = 994  # inline comment kept\n"
        "observation_timeout_ms = 25000\n"
        "tags = [\"alpha\", \"beta\"]\n"
        "ratio = 1.5\n"
        "enabled = true\n"
        "inline_meta = { owner = \"gokhan\", level = 2 }\n"
        "\n"
        "[gui.extra]\n"
        "created_at = 2027-01-01T10:00:00Z\n"
        "items = [1, 2, 3]\n"
        "\n"
        "[custom.nested]\n"
        "note = \"must survive\"\n"
    )
    target.write_text(original, encoding="utf-8")
    os.chmod(target, 0o600)
    result = _run_updater(
        target,
        "collector_uid=995",
        "broker_socket=/run/user/1000/maraton-portal-broker/broker.sock",
        "broker_uid=1000",
    )
    assert result.returncode == 0, result.stderr
    updated_text = target.read_text(encoding="utf-8")
    assert "# user comment kept" in updated_text
    assert "# inline comment kept" in updated_text
    parsed = tomllib.loads(updated_text)
    assert parsed["gui"]["collector_uid"] == 995
    assert parsed["gui"]["broker_uid"] == 1000
    assert parsed["gui"]["broker_socket"] == "/run/user/1000/maraton-portal-broker/broker.sock"
    assert parsed["gui"]["tags"] == ["alpha", "beta"]
    assert parsed["gui"]["ratio"] == 1.5
    assert parsed["gui"]["enabled"] is True
    assert parsed["gui"]["inline_meta"] == {"owner": "gokhan", "level": 2}
    assert parsed["gui"]["extra"]["items"] == [1, 2, 3]
    assert parsed["custom"]["nested"]["note"] == "must survive"


def test_installers_do_not_modify_tracked_maraton_toml() -> None:
    collector_script = (REPO_ROOT / "deploy" / "install-gui-collector.sh").read_text(encoding="utf-8")
    broker_script = (REPO_ROOT / "deploy" / "install-gui-portal-broker.sh").read_text(encoding="utf-8")
    assert "update-gui-runtime-config.py" in collector_script
    assert "update-gui-runtime-config.py" in broker_script
    assert "CONFIG_PATH=\"${REPO_ROOT}/config/maraton.toml\"" not in broker_script
    assert "python3 - \"${REPO_ROOT}/config/maraton.toml\"" not in collector_script
