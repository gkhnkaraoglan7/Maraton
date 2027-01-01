#!/usr/bin/env python3
"""Salt okunur GUI gözlemi. Mouse, klavye veya pencere kontrolü yoktur."""

from __future__ import annotations

import fcntl
import json
import os
import re
import sys
from pathlib import Path
from urllib.parse import unquote, urlparse

PNG_MAGIC = b"\x89PNG\r\n\x1a\n"
SCREENSHOT_LIMIT = 16 * 1024 * 1024
OBSERVATION_ID_RE = re.compile(r"^gui-[0-9a-f]{32}$")
CAPTURE_NAME = "capture.png"


def fail(message: str) -> None:
    print(json.dumps({"ok": False, "error": message}, ensure_ascii=False))
    raise SystemExit(2)


def observe_windows() -> tuple[str, list[str], list[str]]:
    try:
        import gi

        gi.require_version("Atspi", "2.0")
        from gi.repository import Atspi
    except Exception as exc:  # noqa: BLE001
        fail(f"AT-SPI kullanılamıyor: {exc}")

    windows: list[str] = []
    elements: list[str] = []
    focused = ""
    desktop = Atspi.get_desktop(0)
    if desktop is None:
        fail("AT-SPI masaüstü yok")
    for app_index in range(min(desktop.get_child_count(), 32)):
        app = desktop.get_child_at_index(app_index)
        if app is None:
            continue
        app_name = (app.get_name() or "").strip()
        for win_index in range(min(app.get_child_count(), 16)):
            window = app.get_child_at_index(win_index)
            if window is None:
                continue
            title = (window.get_name() or "").strip()
            role = (window.get_role_name() or "").strip()
            if not title:
                continue
            windows.append(title)
            try:
                states = window.get_state_set()
                if states.contains(Atspi.StateType.FOCUSED) or states.contains(
                    Atspi.StateType.ACTIVE
                ):
                    focused = title
            except Exception:
                pass
            if len(elements) < 64:
                elements.append(f"{app_name}:{role}:{title}")
            for child_index in range(min(window.get_child_count(), 12)):
                child = window.get_child_at_index(child_index)
                if child is None or len(elements) >= 64:
                    continue
                child_name = (child.get_name() or "").strip()
                child_role = (child.get_role_name() or "").strip()
                if child_name or child_role:
                    elements.append(f"{child_role}:{child_name}")
    if not windows:
        fail("gözlenen pencere yok")
    if not focused:
        focused = windows[0]
    return focused, windows, elements


def portal_source(uri: str) -> Path:
    parsed = urlparse(uri)
    if parsed.scheme != "file" or parsed.netloc not in {"", "localhost"}:
        fail("screenshot URI geçersiz")
    if parsed.query or parsed.fragment:
        fail("screenshot URI geçersiz")
    source = Path(unquote(parsed.path))
    if not source.is_absolute() or ".." in source.parts:
        fail("screenshot URI path traversal reddedildi")
    try:
        meta = source.lstat()
    except OSError:
        fail("screenshot kaynağı güvenli dosya değil")
    if not stat_is_reg(meta) or source.is_symlink():
        fail("screenshot kaynağı güvenli dosya değil")
    return source


def stat_is_reg(meta: os.stat_result) -> bool:
    return (meta.st_mode & 0o170000) == 0o100000


def read_nofollow(path: Path) -> tuple[bytes, os.stat_result]:
    flags = os.O_RDONLY | getattr(os, "O_NOFOLLOW", 0) | getattr(os, "O_CLOEXEC", 0)
    try:
        fd = os.open(path, flags)
    except OSError:
        fail("screenshot kaynağı açılamadı")
    try:
        meta = os.fstat(fd)
        if not stat_is_reg(meta):
            fail("screenshot kaynağı güvenli dosya değil")
        if meta.st_size > SCREENSHOT_LIMIT:
            fail("screenshot boyut sınırını aşıyor")
        chunks: list[bytes] = []
        remaining = SCREENSHOT_LIMIT + 1
        while remaining > 0:
            chunk = os.read(fd, min(65536, remaining))
            if not chunk:
                break
            chunks.append(chunk)
            remaining -= len(chunk)
        data = b"".join(chunks)
    finally:
        os.close(fd)
    if len(data) > SCREENSHOT_LIMIT:
        fail("screenshot boyut sınırını aşıyor")
    if data[:8] != PNG_MAGIC:
        fail("screenshot PNG değil")
    return data, meta


def require_observation_id(observation_id: str) -> None:
    if not OBSERVATION_ID_RE.fullmatch(observation_id):
        fail("observation kimliği geçersiz")


F_GET_SEALS = getattr(fcntl, "F_GET_SEALS", 1034)
MEMFD_REQUIRED_SEALS = (
    getattr(fcntl, "F_SEAL_WRITE", 0x0008)
    | getattr(fcntl, "F_SEAL_GROW", 0x0004)
    | getattr(fcntl, "F_SEAL_SHRINK", 0x0002)
    | getattr(fcntl, "F_SEAL_SEAL", 0x0001)
)


def fd_is_anonymous_memfd(fd: int) -> bool:
    try:
        target = os.readlink(f"/proc/self/fd/{fd}")
    except OSError:
        return False
    return target.startswith("/memfd:")


def memfd_seals(fd: int) -> int:
    try:
        return int(fcntl.fcntl(fd, F_GET_SEALS))
    except OSError:
        fail("capture seal durumu okunamadı")
    return 0


def capture_link_count_ok(fd: int, meta: os.stat_result) -> bool:
    if not stat_is_reg(meta):
        return False
    if fd_is_anonymous_memfd(fd):
        return meta.st_nlink == 0
    return meta.st_nlink == 1


def capture_memfd_unsealed(fd: int) -> bool:
    if not fd_is_anonymous_memfd(fd):
        return True
    try:
        seals = int(fcntl.fcntl(fd, F_GET_SEALS))
    except OSError:
        return False
    return seals == 0


def capture_memfd_fully_sealed(fd: int) -> bool:
    if not fd_is_anonymous_memfd(fd):
        return False
    try:
        seals = int(fcntl.fcntl(fd, F_GET_SEALS))
    except OSError:
        return False
    return seals & MEMFD_REQUIRED_SEALS == MEMFD_REQUIRED_SEALS


def capture_writable_for_helper(fd: int) -> bool:
    if not fd_is_anonymous_memfd(fd):
        return True
    return capture_memfd_unsealed(fd)


def capture_readable_after_seal(fd: int, meta: os.stat_result) -> bool:
    if not capture_link_count_ok(fd, meta):
        return False
    if fd_is_anonymous_memfd(fd):
        return capture_memfd_fully_sealed(fd)
    return True


def write_inherited_capture(fd_spec: str, data: bytes) -> None:
    if not fd_spec.startswith("/proc/self/fd/"):
        fail("capture descriptor geçersiz")
    suffix = fd_spec.rsplit("/", 1)[-1]
    if not suffix.isdigit():
        fail("capture descriptor geçersiz")
    if len(data) > SCREENSHOT_LIMIT:
        fail("screenshot boyut sınırını aşıyor")
    flags = os.O_RDWR | getattr(os, "O_CLOEXEC", 0)
    try:
        fd = os.open(fd_spec, flags)
    except OSError:
        fail("capture descriptor açılamadı")
    try:
        meta = os.fstat(fd)
        if not capture_link_count_ok(fd, meta):
            fail("capture düzenli tek bağlantılı dosya değil")
        if not capture_writable_for_helper(fd):
            fail("capture mühürlü veya yazılamaz")
        if meta.st_uid != os.getuid():
            fail("capture sahibi geçersiz")
        if (meta.st_mode & 0o777) != 0o600:
            fail("capture izni 0600 değil")
        os.ftruncate(fd, 0)
        os.lseek(fd, 0, os.SEEK_SET)
        written = 0
        while written < len(data):
            chunk = os.write(fd, data[written:])
            if chunk <= 0:
                raise OSError("short write")
            written += chunk
        os.fsync(fd)
        written_meta = os.fstat(fd)
        if written_meta.st_size != len(data) or not capture_link_count_ok(fd, written_meta):
            fail("capture yazımı doğrulanamadı")
        if not capture_writable_for_helper(fd):
            fail("capture yazımı sonrası mühür durumu geçersiz")
    except OSError:
        fail("screenshot hedefi yazılamadı")
    finally:
        os.close(fd)


def _trusted_runtime_dir() -> str:
    runtime = os.environ.get("XDG_RUNTIME_DIR", "").strip()
    if runtime:
        if not os.path.isabs(runtime) or runtime != os.path.normpath(runtime):
            fail("XDG_RUNTIME_DIR geçersiz")
        try:
            meta = os.lstat(runtime)
        except OSError:
            fail("XDG_RUNTIME_DIR doğrulanamadı")
        if stat_is_lnk(meta) or not stat_is_dir(meta):
            fail("XDG_RUNTIME_DIR güvenilir dizin değil")
        if meta.st_uid != os.getuid() or (meta.st_mode & 0o777) != 0o700:
            fail("XDG_RUNTIME_DIR sahipliği veya izni geçersiz")
        return runtime
    fallback = f"/tmp/maraton-gui-runtime-{os.getuid()}"
    try:
        os.mkdir(fallback, 0o700)
    except FileExistsError:
        pass
    except OSError:
        fail("geçici GUI runtime dizini oluşturulamadı")
    try:
        meta = os.lstat(fallback)
    except OSError:
        fail("geçici GUI runtime dizini doğrulanamadı")
    if stat_is_lnk(meta) or not stat_is_dir(meta):
        fail("geçici GUI runtime dizini güvenilir değil")
    if meta.st_uid != os.getuid() or (meta.st_mode & 0o777) != 0o700:
        fail("geçici GUI runtime dizini sahipliği veya izni geçersiz")
    return fallback


def stat_is_dir(meta: os.stat_result) -> bool:
    return (meta.st_mode & 0o170000) == 0o040000


def stat_is_lnk(meta: os.stat_result) -> bool:
    return (meta.st_mode & 0o170000) == 0o120000


def acquire_portal_screenshot_lock() -> int:
    directory = _trusted_runtime_dir()
    path = os.path.join(directory, f"maraton-gui-portal-{os.getuid()}.lock")
    nofollow = getattr(os, "O_NOFOLLOW", 0)
    cloexec = getattr(os, "O_CLOEXEC", 0)
    created = False
    try:
        fd = os.open(path, os.O_RDWR | os.O_CREAT | os.O_EXCL | cloexec | nofollow, 0o600)
        created = True
    except FileExistsError:
        try:
            fd = os.open(path, os.O_RDWR | cloexec | nofollow)
        except OSError:
            fail("portal screenshot kilidi açılamadı")
    except OSError:
        fail("portal screenshot kilidi açılamadı")
    try:
        if created:
            os.fchmod(fd, 0o600)
        meta = os.fstat(fd)
        named = os.lstat(path)
        if stat_is_lnk(named) or not stat_is_reg(meta) or not stat_is_reg(named):
            fail("portal screenshot kilit dosyası geçersiz")
        if meta.st_nlink != 1 or named.st_nlink != 1:
            fail("portal screenshot kilit bağlantı sayısı geçersiz")
        if meta.st_uid != os.getuid() or named.st_uid != os.getuid():
            fail("portal screenshot kilit sahibi geçersiz")
        if (meta.st_mode & 0o777) != 0o600 or (named.st_mode & 0o777) != 0o600:
            fail("portal screenshot kilit izni 0600 değil")
        if meta.st_ino != named.st_ino or meta.st_dev != named.st_dev:
            fail("portal screenshot kilit inode uyuşmuyor")
        fcntl.flock(fd, fcntl.LOCK_EX)
        locked = os.fstat(fd)
        named_after = os.lstat(path)
        if locked.st_ino != named_after.st_ino or locked.st_dev != named_after.st_dev:
            fail("portal screenshot kilit yarışı reddedildi")
        if locked.st_nlink != 1 or named_after.st_nlink != 1:
            fail("portal screenshot kilit bağlantı sayısı geçersiz")
    except SystemExit:
        os.close(fd)
        raise
    except OSError:
        os.close(fd)
        fail("portal screenshot kilidi alınamadı")
    return fd


def capture_screenshot(observation_id: str, capture_fd: str) -> None:
    try:
        import dbus
        from dbus.mainloop.glib import DBusGMainLoop
        from gi.repository import GLib
    except Exception as exc:  # noqa: BLE001
        fail(f"portal screenshot bağımlılığı yok: {exc}")

    lock_fd = acquire_portal_screenshot_lock()
    try:
        result: dict[str, object] = {}
        try:
            DBusGMainLoop(set_as_default=True)
            bus = dbus.SessionBus()
            portal = bus.get_object(
                "org.freedesktop.portal.Desktop", "/org/freedesktop/portal/desktop"
            )
            iface = dbus.Interface(portal, "org.freedesktop.portal.Screenshot")
            loop = GLib.MainLoop()

            def on_response(response, results):  # noqa: ANN001
                result["response"] = int(response)
                result["uri"] = str(results.get("uri", ""))
                loop.quit()

            handle = iface.Screenshot("", {"interactive": dbus.Boolean(False)})
            request = bus.get_object("org.freedesktop.portal.Desktop", handle)
            request.connect_to_signal(
                "Response", on_response, dbus_interface="org.freedesktop.portal.Request"
            )
            GLib.timeout_add_seconds(12, loop.quit)
            loop.run()
        except SystemExit:
            raise
        except Exception as exc:  # noqa: BLE001
            fail(f"portal screenshot başarısız: {exc}")
        response = result.get("response")
        if response == 1:
            fail("portal screenshot izni reddedildi")
        if response != 0 or not result.get("uri"):
            fail("portal screenshot başarısız")
        source = portal_source(str(result["uri"]))
        data, _source_meta = read_nofollow(source)
        write_inherited_capture(capture_fd, data)
        require_observation_id(observation_id)
    finally:
        try:
            fcntl.flock(lock_fd, fcntl.LOCK_UN)
        except OSError:
            pass
        os.close(lock_fd)


def main() -> None:
    if len(sys.argv) != 3:
        fail("observation kimliği ve capture descriptor gerekli")
    observation_id = sys.argv[1]
    capture_fd = sys.argv[2]
    require_observation_id(observation_id)
    if not capture_fd.startswith("/proc/self/fd/"):
        fail("capture descriptor geçersiz")
    if not (os.environ.get("WAYLAND_DISPLAY") or os.environ.get("DISPLAY")):
        fail("GUI oturumu yok")
    focused, windows, elements = observe_windows()
    capture_screenshot(observation_id, capture_fd)
    print(
        json.dumps(
            {
                "ok": True,
                "focused_window": focused,
                "windows": windows,
                "ui_elements": elements,
                "observation_id": observation_id,
                "screenshot_name": CAPTURE_NAME,
            },
            ensure_ascii=False,
        )
    )


if __name__ == "__main__":
    main()
