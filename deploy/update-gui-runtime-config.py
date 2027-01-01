#!/usr/bin/env python3
"""Atomically update host-specific MARATON GUI runtime configuration.

Default target: ${XDG_CONFIG_HOME:-$HOME/.config}/maraton/gui-runtime.toml
When --target-user is given (e.g. from a root installer), resolves that user's
home directory, UID, and GID from pwd and ensures directory mode 0700 and file
mode 0600 owned by the target user. Never modifies tracked repository files.
"""

from __future__ import annotations

import argparse
import os
import pathlib
import pwd
import stat
import sys
import tempfile
import tomllib

ALLOWED_KEYS = {
    "collector_socket": str,
    "collector_uid": int,
    "broker_socket": str,
    "broker_uid": int,
    "observation_timeout_ms": int,
    "screenshot_byte_limit": int,
}

KEY_ORDER = [
    "collector_socket",
    "collector_uid",
    "broker_socket",
    "broker_uid",
    "observation_timeout_ms",
    "screenshot_byte_limit",
]


def parse_value(key: str, raw: str) -> str | int:
    expected = ALLOWED_KEYS.get(key)
    if expected is None:
        raise SystemExit(f"bilinmeyen GUI yapılandırma anahtarı: {key}")
    if expected is int:
        try:
            value = int(raw, 10)
        except ValueError as exc:
            raise SystemExit(f"geçersiz tamsayı değer ({key}): {raw}") from exc
        if value < 0:
            raise SystemExit(f"negatif değer reddedildi ({key}): {raw}")
        if key.endswith("_uid") and value > 0xFFFFFFFF:
            raise SystemExit(f"UID sınır dışında ({key}): {raw}")
        if key in {"observation_timeout_ms", "screenshot_byte_limit"} and value == 0:
            raise SystemExit(f"sıfır değer reddedildi ({key}): {raw}")
        return value
    if "\n" in raw or "\r" in raw or "\x00" in raw:
        raise SystemExit(f"geçersiz karakter ({key})")
    return raw


def format_toml_value(value: str | int) -> str:
    if isinstance(value, int):
        return str(value)
    escaped = value.replace("\\", "\\\\").replace('"', '\\"')
    return f'"{escaped}"'


def resolve_target(
    config_path: str | None,
    target_user: str | None,
) -> tuple[pathlib.Path, int, int]:
    if target_user:
        entry = pwd.getpwnam(target_user)
        uid, gid = entry.pw_uid, entry.pw_gid
        if config_path:
            path = pathlib.Path(config_path)
        else:
            # Do not leak root's XDG_CONFIG_HOME when installing for another user.
            if os.geteuid() == uid and os.environ.get("XDG_CONFIG_HOME"):
                base = pathlib.Path(os.environ["XDG_CONFIG_HOME"])
            else:
                base = pathlib.Path(entry.pw_dir) / ".config"
            path = base / "maraton" / "gui-runtime.toml"
        return path, uid, gid

    uid, gid = os.geteuid(), os.getegid()
    if config_path:
        return pathlib.Path(config_path), uid, gid
    xdg = os.environ.get("XDG_CONFIG_HOME")
    if xdg:
        base = pathlib.Path(xdg)
    else:
        home = os.environ.get("HOME")
        if not home:
            raise SystemExit("HOME veya XDG_CONFIG_HOME gerekli")
        base = pathlib.Path(home) / ".config"
    return base / "maraton" / "gui-runtime.toml", uid, gid


def ensure_private_dir(path: pathlib.Path, uid: int, gid: int) -> None:
    if path.exists() or path.is_symlink():
        meta = os.lstat(path)
        if stat.S_ISLNK(meta.st_mode) or not stat.S_ISDIR(meta.st_mode):
            raise SystemExit(f"config üst dizini normal dizin değil: {path}")
        if os.geteuid() == 0:
            os.chown(path, uid, gid)
        elif meta.st_uid != uid:
            raise SystemExit(f"config üst dizini hedef kullanıcıya ait değil: {path}")
        os.chmod(path, 0o700)
        return
    # Create missing parents without leaving the leaf directory world-accessible.
    if not path.parent.exists():
        path.parent.mkdir(parents=True, exist_ok=True)
    os.mkdir(path, 0o700)
    if os.geteuid() == 0:
        os.chown(path, uid, gid)
    os.chmod(path, 0o700)


def read_existing_gui_table(path: pathlib.Path, uid: int) -> tuple[dict[str, object], dict[str, object]]:
    try:
        meta = os.lstat(path)
    except FileNotFoundError:
        return {}, {}
    if stat.S_ISLNK(meta.st_mode) or not stat.S_ISREG(meta.st_mode):
        raise SystemExit(f"config yolu normal dosya değil: {path}")
    if os.geteuid() != 0 and meta.st_uid != uid:
        raise SystemExit(f"config dosyası hedef kullanıcıya ait değil: {path}")
    flags = os.O_RDONLY | getattr(os, "O_NOFOLLOW", 0) | getattr(os, "O_CLOEXEC", 0)
    fd = os.open(path, flags)
    try:
        data = os.fdopen(fd, "rb").read()
    except Exception:
        raise
    parsed = tomllib.loads(data.decode("utf-8"))
    gui = dict(parsed.get("gui", {})) if isinstance(parsed.get("gui"), dict) else {}
    other = {k: v for k, v in parsed.items() if k != "gui"}
    return gui, other


def serialize_config(gui: dict[str, object], other: dict[str, object]) -> str:
    lines = [
        "# Host-specific MARATON GUI runtime configuration (untracked).",
        "# Updated atomically by deploy/install-gui-collector.sh and deploy/install-gui-portal-broker.sh.",
        "",
        "[gui]",
    ]
    seen: set[str] = set()
    for key in KEY_ORDER:
        if key in gui:
            val = gui[key]
            if isinstance(val, (str, int)) and not isinstance(val, bool):
                lines.append(f"{key} = {format_toml_value(val)}")
                seen.add(key)
    for key in sorted(gui):
        if key not in seen:
            val = gui[key]
            if isinstance(val, (str, int)) and not isinstance(val, bool):
                lines.append(f"{key} = {format_toml_value(val)}")
    for section in sorted(other):
        value = other[section]
        if isinstance(value, dict):
            lines.append("")
            lines.append(f"[{section}]")
            for k, v in value.items():
                if isinstance(v, (str, int)) and not isinstance(v, bool):
                    lines.append(f"{k} = {format_toml_value(v)}")
                elif isinstance(v, bool):
                    lines.append(f"{k} = {'true' if v else 'false'}")
    content = "\n".join(lines) + "\n"
    # Validate serialized TOML before writing.
    tomllib.loads(content)
    return content


def write_atomic(path: pathlib.Path, content: str, uid: int, gid: int) -> None:
    parent = path.parent
    fd, tmp_name = tempfile.mkstemp(prefix=".gui-runtime-", suffix=".tmp", dir=parent)
    tmp_path = pathlib.Path(tmp_name)
    try:
        os.fchmod(fd, 0o600)
        if os.geteuid() == 0:
            os.fchown(fd, uid, gid)
        data = content.encode("utf-8")
        written = 0
        while written < len(data):
            chunk = os.write(fd, data[written:])
            if chunk <= 0:
                raise OSError("short write")
            written += chunk
        os.fsync(fd)
        os.close(fd)
        fd = -1
        os.replace(tmp_path, path)
        dir_fd = os.open(parent, os.O_RDONLY | getattr(os, "O_DIRECTORY", 0))
        try:
            os.fsync(dir_fd)
        finally:
            os.close(dir_fd)
    except Exception:
        if fd >= 0:
            os.close(fd)
        try:
            os.unlink(tmp_path)
        except OSError:
            pass
        raise


def main() -> None:
    parser = argparse.ArgumentParser(description="Atomically update gui-runtime.toml")
    parser.add_argument("--config-path", help="Explicit target config file path")
    parser.add_argument("--target-user", help="Target system username for ownership/HOME")
    parser.add_argument(
        "--set",
        dest="updates",
        action="append",
        default=[],
        metavar="KEY=VALUE",
        help="Key=value pair to update under [gui]",
    )
    args = parser.parse_args()

    if not args.updates:
        raise SystemExit("en az bir --set KEY=VALUE gerekli")

    path, uid, gid = resolve_target(args.config_path, args.target_user)
    ensure_private_dir(path.parent, uid, gid)
    gui, other = read_existing_gui_table(path, uid)

    for item in args.updates:
        if "=" not in item:
            raise SystemExit(f"geçersiz --set biçimi (KEY=VALUE): {item}")
        key, raw_val = item.split("=", 1)
        key = key.strip()
        gui[key] = parse_value(key, raw_val)

    content = serialize_config(gui, other)
    write_atomic(path, content, uid, gid)
    print(str(path))


if __name__ == "__main__":
    main()
