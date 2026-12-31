#!/usr/bin/env python3
"""Salt okunur GUI gözlemi. Mouse, klavye veya pencere kontrolü yoktur."""

from __future__ import annotations

import json
import os
import shutil
import sys
from pathlib import Path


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


def capture_screenshot(dest: Path) -> Path:
    try:
        import dbus
        from dbus.mainloop.glib import DBusGMainLoop
        from gi.repository import GLib
    except Exception as exc:  # noqa: BLE001
        fail(f"portal screenshot bağımlılığı yok: {exc}")

    DBusGMainLoop(set_as_default=True)
    bus = dbus.SessionBus()
    portal = bus.get_object(
        "org.freedesktop.portal.Desktop", "/org/freedesktop/portal/desktop"
    )
    iface = dbus.Interface(portal, "org.freedesktop.portal.Screenshot")
    result: dict[str, object] = {}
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
    if result.get("response") != 0 or not result.get("uri"):
        fail("portal screenshot başarısız")
    uri = str(result["uri"])
    if not uri.startswith("file://"):
        fail("screenshot URI geçersiz")
    source = Path(uri[7:])
    if not source.is_file():
        fail("screenshot dosyası yok")
    target = dest / "screenshot.png"
    shutil.copyfile(source, target)
    pictures = Path.home() / "Resimler"
    pictures_en = Path.home() / "Pictures"
    for folder in (pictures, pictures_en):
        try:
            if source.parent.resolve() == folder.resolve() and source.name.startswith(
                "Screenshot"
            ):
                source.unlink(missing_ok=True)
        except OSError:
            pass
    header = target.read_bytes()[:8]
    if header != b"\x89PNG\r\n\x1a\n":
        fail("screenshot PNG değil")
    if target.stat().st_size > 16 * 1024 * 1024:
        fail("screenshot boyut sınırını aşıyor")
    return target


def main() -> None:
    if len(sys.argv) != 2:
        fail("hedef dizin gerekli")
    dest = Path(sys.argv[1])
    dest.mkdir(parents=True, exist_ok=True)
    if not (os.environ.get("WAYLAND_DISPLAY") or os.environ.get("DISPLAY")):
        fail("GUI oturumu yok")
    focused, windows, elements = observe_windows()
    screenshot = capture_screenshot(dest)
    print(
        json.dumps(
            {
                "ok": True,
                "focused_window": focused,
                "windows": windows,
                "ui_elements": elements,
                "screenshot_path": str(screenshot),
            },
            ensure_ascii=False,
        )
    )


if __name__ == "__main__":
    main()
