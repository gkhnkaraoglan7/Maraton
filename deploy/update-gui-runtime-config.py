#!/usr/bin/env python3
"""Atomically update host-specific MARATON GUI runtime configuration.

Default target: ${XDG_CONFIG_HOME:-$HOME/.config}/maraton/gui-runtime.toml
When --target-user is given (e.g. from a root installer), resolves that user's
home directory, UID, and GID from pwd and ensures directory mode 0700 and file
mode 0600 owned by the target user. Never modifies tracked repository files.

Safety guarantees:
- Exclusive flock lock file serializes concurrent updates (no lost updates).
- In-place TOML text editing preserves unknown keys, comments, sections, nested
  tables, arrays, floats, booleans, inline tables, and datetimes losslessly.
- Fail-closed post-edit verification checks with tomllib that every untouched
  key and section is unchanged before atomic temp + fsync + replace + dir fsync.
"""

from __future__ import annotations

import argparse
import contextlib
import copy
import fcntl
import os
import pathlib
import pwd
import re
import stat
import tempfile
import tomllib
from collections.abc import Iterator

ALLOWED_KEYS = {
    "collector_socket": str,
    "collector_uid": int,
    "broker_socket": str,
    "broker_uid": int,
    "observation_timeout_ms": int,
    "screenshot_byte_limit": int,
}

SECTION_HEADER_RE = re.compile(r"^\s*\[\s*([^\[\]]+?)\s*\]\s*(?:#.*)?$")
GUI_HEADER_RE = re.compile(r"^\s*\[\s*gui\s*\]\s*(?:#.*)?$")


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
    if not path.parent.exists():
        path.parent.mkdir(parents=True, exist_ok=True)
    os.mkdir(path, 0o700)
    if os.geteuid() == 0:
        os.chown(path, uid, gid)
    os.chmod(path, 0o700)


def _open_lock_file(lock_path: pathlib.Path) -> tuple[int, bool]:
    flags_create = (
        os.O_CREAT
        | os.O_EXCL
        | os.O_RDWR
        | getattr(os, "O_NOFOLLOW", 0)
        | getattr(os, "O_CLOEXEC", 0)
    )
    flags_open = (
        os.O_RDWR | getattr(os, "O_NOFOLLOW", 0) | getattr(os, "O_CLOEXEC", 0)
    )
    try:
        return os.open(lock_path, flags_create, 0o600), True
    except FileExistsError:
        pass
    except OSError as exc:
        raise SystemExit(f"lock dosyası açılamadı ({lock_path}): {exc}") from exc
    try:
        return os.open(lock_path, flags_open), False
    except OSError as exc:
        raise SystemExit(f"lock dosyası açılamadı ({lock_path}): {exc}") from exc


def _validate_lock_fd(fd: int, lock_path: pathlib.Path, uid: int) -> None:
    meta = os.fstat(fd)
    if stat.S_ISLNK(meta.st_mode) or not stat.S_ISREG(meta.st_mode) or meta.st_nlink != 1:
        raise SystemExit(f"lock yolu düzenli tek bağlantılı dosya değil: {lock_path}")
    if meta.st_uid != uid:
        raise SystemExit(f"lock dosyası hedef kullanıcıya ait değil: {lock_path}")
    if stat.S_IMODE(meta.st_mode) != 0o600:
        raise SystemExit(f"lock dosyası izni 0600 değil: {lock_path}")
    try:
        path_meta = os.lstat(lock_path)
    except OSError as exc:
        raise SystemExit(f"lock yolu doğrulanamadı ({lock_path}): {exc}") from exc
    if stat.S_ISLNK(path_meta.st_mode) or not stat.S_ISREG(path_meta.st_mode):
        raise SystemExit(f"lock yolu normal dosya değil: {lock_path}")
    if path_meta.st_ino != meta.st_ino or path_meta.st_dev != meta.st_dev:
        raise SystemExit(f"lock yolu açık descriptor ile uyuşmuyor: {lock_path}")
    if path_meta.st_uid != uid or stat.S_IMODE(path_meta.st_mode) != 0o600:
        raise SystemExit(f"lock dosyası sahibi veya izni geçersiz: {lock_path}")


@contextlib.contextmanager
def acquire_config_lock(config_path: pathlib.Path, uid: int, gid: int) -> Iterator[None]:
    if os.geteuid() != 0 and os.geteuid() != uid:
        raise SystemExit("lock dosyası hedef kullanıcı dışında oluşturulamaz")
    lock_path = config_path.parent / ".gui-runtime.lock"
    fd = -1
    locked = False
    try:
        fd, created = _open_lock_file(lock_path)
        if created:
            if os.geteuid() == 0:
                os.fchown(fd, uid, gid)
            os.fchmod(fd, 0o600)
        _validate_lock_fd(fd, lock_path, uid)
        fcntl.flock(fd, fcntl.LOCK_EX)
        locked = True
        # Re-check after waiting: another process must not have replaced the lock path.
        _validate_lock_fd(fd, lock_path, uid)
        yield
    finally:
        if fd >= 0:
            try:
                if locked:
                    fcntl.flock(fd, fcntl.LOCK_UN)
            finally:
                os.close(fd)


def read_existing_text(path: pathlib.Path, uid: int) -> str | None:
    try:
        meta = os.lstat(path)
    except FileNotFoundError:
        return None
    if stat.S_ISLNK(meta.st_mode) or not stat.S_ISREG(meta.st_mode):
        raise SystemExit(f"config yolu normal dosya değil: {path}")
    if os.geteuid() != 0 and meta.st_uid != uid:
        raise SystemExit(f"config dosyası hedef kullanıcıya ait değil: {path}")
    flags = os.O_RDONLY | getattr(os, "O_NOFOLLOW", 0) | getattr(os, "O_CLOEXEC", 0)
    fd = os.open(path, flags)
    with os.fdopen(fd, "rb") as fh:
        data = fh.read()
    text = data.decode("utf-8")
    # Fail closed on already-corrupt TOML.
    tomllib.loads(text)
    return text


def _line_toggles_multiline(line: str, state: str | None) -> str | None:
    """Track triple-quoted TOML multiline strings across lines."""
    i = 0
    n = len(line)
    while i < n:
        if state is None:
            ch = line[i]
            if ch == "#":
                break
            if line[i : i + 3] in ('"""', "'''"):
                state = line[i : i + 3]
                i += 3
                continue
            if ch in ('"', "'"):
                quote = ch
                i += 1
                while i < n:
                    if quote == '"' and line[i] == "\\":
                        i += 2
                        continue
                    if line[i] == quote:
                        i += 1
                        break
                    i += 1
                continue
            i += 1
        else:
            if state == '"""' and line[i] == "\\":
                i += 2
                continue
            if line[i : i + 3] == state:
                state = None
                i += 3
                continue
            i += 1
    return state


def find_gui_section(lines: list[str]) -> tuple[int, int] | None:
    """Return (header_index, end_index_exclusive) for the unique [gui] table."""
    matches: list[tuple[int, int]] = []
    state: str | None = None
    in_gui = False
    gui_start = -1

    for idx, line in enumerate(lines):
        prev_state = state
        state = _line_toggles_multiline(line, state)
        if prev_state is not None:
            continue
        if SECTION_HEADER_RE.match(line):
            if in_gui:
                matches.append((gui_start, idx))
                in_gui = False
            if GUI_HEADER_RE.match(line):
                in_gui = True
                gui_start = idx
    if in_gui:
        matches.append((gui_start, len(lines)))
    if len(matches) > 1:
        raise SystemExit("config dosyasında birden fazla [gui] bölümü var; güncellenmedi")
    return matches[0] if matches else None


def _split_inline_comment(line: str) -> str:
    """Return trailing whitespace+comment from a single-line TOML assignment, if any."""
    in_str: str | None = None
    i = 0
    n = len(line)
    while i < n:
        ch = line[i]
        if in_str is None:
            if ch in ('"', "'"):
                in_str = ch
            elif ch == "#":
                prefix = line[:i]
                ws_len = len(prefix) - len(prefix.rstrip(" \t"))
                return line[i - ws_len :]
        else:
            if in_str == '"' and ch == "\\":
                i += 2
                continue
            if ch == in_str:
                in_str = None
        i += 1
    return ""


def _assignment_span_end(lines: list[str], start: int, end: int) -> int:
    """Reject multiline values we cannot safely replace without risking loss."""
    line = lines[start]
    rhs = line.split("=", 1)[1].lstrip()
    if rhs.startswith('"""') or rhs.startswith("'''"):
        state = _line_toggles_multiline(rhs, None)
        if state is not None:
            raise SystemExit(
                f"çok satırlı değer güvenli olarak güncellenemiyor (satır {start + 1})"
            )
    if rhs.startswith("[") and "]" not in rhs:
        raise SystemExit(
            f"çok satırlı dizi değeri güvenli olarak güncellenemiyor (satır {start + 1})"
        )
    if rhs.startswith("{") and "}" not in rhs:
        raise SystemExit(
            f"çok satırlı inline tablo güvenli olarak güncellenemiyor (satır {start + 1})"
        )
    return start + 1


def update_toml_lossless(existing: str | None, updates: dict[str, str | int]) -> str:
    if existing is None:
        lines = [
            "# Host-specific MARATON GUI runtime configuration (untracked).",
            "# Updated atomically with file locking by MARATON install scripts.",
            "",
            "[gui]",
        ]
        for key, value in updates.items():
            lines.append(f"{key} = {format_toml_value(value)}")
        new_text = "\n".join(lines) + "\n"
        tomllib.loads(new_text)
        return new_text

    before_parsed = tomllib.loads(existing)
    if "gui" in before_parsed and not isinstance(before_parsed["gui"], dict):
        raise SystemExit("mevcut [gui] alanı tablo değil; güncellenmedi")

    # Preserve original trailing newline convention.
    lines = existing.splitlines()
    ends_with_nl = existing.endswith("\n")
    section = find_gui_section(lines)

    if section is None:
        if lines and lines[-1].strip() != "":
            lines.append("")
        lines.append("[gui]")
        for key, value in updates.items():
            lines.append(f"{key} = {format_toml_value(value)}")
    else:
        start, end = section
        updated_keys: set[str] = set()
        state: str | None = None
        idx = start + 1
        while idx < end:
            line = lines[idx]
            prev_state = state
            state = _line_toggles_multiline(line, state)
            if prev_state is not None:
                idx += 1
                continue
            stripped = line.strip()
            if not stripped or stripped.startswith("#"):
                idx += 1
                continue
            for key, value in updates.items():
                match = re.match(rf"^(\s*{re.escape(key)}\s*=\s*)(.*)$", line)
                if match:
                    if key in updated_keys:
                        raise SystemExit(f"yinelenen anahtar ({key}); güncellenmedi")
                    _assignment_span_end(lines, idx, end)
                    comment = _split_inline_comment(match.group(2))
                    lines[idx] = f"{match.group(1)}{format_toml_value(value)}{comment}"
                    updated_keys.add(key)
                    break
            idx += 1

        missing = [(k, v) for k, v in updates.items() if k not in updated_keys]
        if missing:
            # Insert right before trailing blank lines inside [gui] so formatting stays clean.
            insert_at = end
            while insert_at > start + 1 and lines[insert_at - 1].strip() == "":
                insert_at -= 1
            for offset, (key, value) in enumerate(missing):
                lines.insert(insert_at + offset, f"{key} = {format_toml_value(value)}")

    new_text = "\n".join(lines) + ("\n" if ends_with_nl or existing == "" else "")
    after_parsed = tomllib.loads(new_text)

    # Verify lossless preservation: every non-updated field across the whole document must match.
    expected = copy.deepcopy(before_parsed)
    expected_gui = expected.setdefault("gui", {})
    if not isinstance(expected_gui, dict):
        raise SystemExit("beklenmeyen [gui] yapısı; güncellenmedi")
    for key, value in updates.items():
        expected_gui[key] = value
    if after_parsed != expected:
        raise SystemExit(
            "TOML güncellemesi bilinmeyen alan veya veri tipini değiştirecekti; işlem iptal edildi"
        )
    return new_text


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

    updates: dict[str, str | int] = {}
    for item in args.updates:
        if "=" not in item:
            raise SystemExit(f"geçersiz --set biçimi (KEY=VALUE): {item}")
        key, raw_val = item.split("=", 1)
        key = key.strip()
        updates[key] = parse_value(key, raw_val)

    path, uid, gid = resolve_target(args.config_path, args.target_user)
    ensure_private_dir(path.parent, uid, gid)
    with acquire_config_lock(path, uid, gid):
        existing = read_existing_text(path, uid)
        new_text = update_toml_lossless(existing, updates)
        write_atomic(path, new_text, uid, gid)
    print(str(path))


if __name__ == "__main__":
    main()
