"""Verify the painted palette and continuous input on a private headless display.

Run via archive_integration.py BIN EMPTY_OUT --registry /path/to/at-spi2-registryd
--appearance-focus. Add Mosaic's pointer fixture and wtype to PATH. The harness
places its compositor, app processes, process list and files in private namespaces.
Never acts on the caller's desktop and does not simulate screen-reader speech.
"""

import json
import os
import shutil
import subprocess as sp
import time
from gi.repository import Atspi, Gio, GLib


def verify(b, root, launch, wait, walk, find, owner):
    def command(*args):
        return sp.run(
            list(map(str, args)), check=True, capture_output=True, timeout=10
        ).stdout

    def pixels(mode):
        # Ignore the compositor border, panel, dock and banner corner. Only one
        # application (above the blank synthetic wallpaper) is open per sample.
        image = command("grim", "-t", "ppm", "-")
        header, dim, depth, data = image.split(b"\n", 3)
        assert header == b"P6" and depth == b"255"
        w, h = map(int, dim.split())
        roles = (
            ("#F5F7FB", "#EDF0F5", "#F0F3F8", "#FFFFFF")
            if mode == "light"
            else ("#1C1F28", "#191C24", "#232630", "#282B33")
        )
        palette = {bytes.fromhex(c[1:]) for c in roles}
        return sum(
            data[i : i + 3] in palette
            for y in range(h // 4, 3 * h // 4, 4)
            for x in range(w // 4, 3 * w // 4, 4)
            for i in [3 * (y * w + x)]
        )

    def stop(p):
        p.terminate()
        p.wait(4)
        time.sleep(0.15)

    def picture(p, mode):
        def seen():
            assert p.poll() is None, "Application exited while changing palette"
            return (
                pixels(mode) > 550
                and pixels(mode) > pixels("light" if mode == "dark" else "dark") * 2
            )

        wait(seen, f"{p.args[0]} {mode} visible palette", 7)
        return pixels(mode)

    report = {}
    cfg = root / "cfg/mosaic-shell/config.toml"

    def write(mode, revision):
        cfg.parent.mkdir(exist_ok=True)
        dst = cfg.with_suffix(".new")
        dst.write_text(
            f"schema_version=2\nrevision={revision}\npins=[]\n[theme]\nmode='{mode}'\n"
        )
        dst.replace(cfg)

    files = launch(b / "mosaic-files")
    wait(lambda: owner("org.freedesktop.FileManager1"), "Files ready, Shell1 offline")
    offline = [picture(files, "dark")]
    write("light", 1)
    offline.append(picture(files, "light"))
    write("dark", 2)
    offline.append(picture(files, "dark"))
    assert not owner("org.mosaic.Shell1")
    report["offline_atomic_file_replacements"] = offline
    # Labwc headless has no physical keyboard. Keep an inert virtual keyboard
    # attached so unplugging wtype after one string cannot deactivate the seat.
    launch("wtype", "-s", "60000")
    # Keep the application alive across the arrival of the settings authority.
    launch(b / "mosaic-session")
    wait(
        lambda: owner("org.mosaic.Shell1") and owner("org.freedesktop.Notifications"),
        "private shell and notification registrar",
    )

    def mode(value):
        command(
            b / "shellctl",
            "config",
            "set",
            f"theme.mode='{value}'\ngeneral.reduced_motion=true",
        )

    mode("light")
    picture(files, "light")
    mode("dark")
    picture(files, "dark")

    def key(*args):
        command("wtype", *args)

    def active(value):
        while GLib.MainContext.default().pending():
            GLib.MainContext.default().iteration(False)
        for obj in walk(Atspi.get_desktop(0)):
            try:
                if obj.get_role_name() not in ("text", "entry", "password text"):
                    continue
                obj.clear_cache()
                if obj.get_state_set().contains(Atspi.StateType.FOCUSED) and (
                    value is None or Atspi.Text.get_text(obj, 0, -1) == value
                ):
                    return obj
            except GLib.Error:
                pass
        return None

    # Select Files normally after the compositor has mapped all shell surfaces.
    # This activation establishes the initial focus; do not activate or refocus
    # anything from here until after the notification update and dismissal.
    command(b / "mosaic-files", root / "fixtures")
    time.sleep(0.25)

    # Resolve the live search field via AT-SPI and click with the private virtual pointer.
    def entry_on_screen():
        for node in walk(Atspi.get_desktop(0)):
            try:
                if node.get_role_name() == "entry" and node.get_state_set().contains(
                    Atspi.StateType.EDITABLE
                ):
                    rect = node.get_extents(Atspi.CoordType.WINDOW)
                    if rect.width > 5 and rect.height > 5:
                        return rect
            except GLib.Error:
                pass
        return None

    rect = wait(entry_on_screen, "editable search field geometry")
    pointer = shutil.which("mosaic-pointer-fixture")
    if not pointer:
        raise RuntimeError("mosaic-pointer-fixture required in PATH")

    def click_at(rect):
        with sp.Popen(
            [pointer, "1280", "720"], stdin=sp.PIPE, stdout=sp.PIPE, text=True
        ) as mouse:

            def point(cmd):
                mouse.stdin.write(cmd + "\n")
                mouse.stdin.flush()
                assert mouse.stdout.readline().strip() == "ok"

            time.sleep(0.15)
            point(f"move {rect.x + rect.width // 2} {rect.y + rect.height // 2}")
            point("button 272 1")
            point("button 272 0")
            mouse.stdin.write("quit\n")
            mouse.stdin.flush()
            mouse.wait(3)

    click_at(rect)
    # Typing also gives GTK its native focus-in event for this virtual seat.
    key("x")
    wait(lambda: active("x"), "focused editable field before notification", 5)
    key("-M", "ctrl", "-k", "a", "-m", "ctrl")
    key("focusA")
    entry = wait(lambda: active("focusA"), "real focused Files search entry")
    lost = []

    def on_focus(event):
        if event.source == entry and not event.detail1:
            lost.append(event.type)

    events = Atspi.EventListener.new(on_focus)
    events.register("object:state-changed:focused")
    con = Gio.bus_get_sync(Gio.BusType.SESSION)
    svc = "org.freedesktop.Notifications"
    path = "/org/freedesktop/Notifications"

    def notify(old, title):
        args = GLib.Variant(
            "(susssasa{sv}i)",
            ("Mosaic test", old, "", title, "Synthetic only", [], {}, 0),
        )
        return con.call_sync(
            svc, path, svc, "Notify", args, None, Gio.DBusCallFlags.NONE, 2000, None
        ).unpack()[0]

    def shown(title):
        # GTK accessible notification nodes are not all Named; its summary label is.
        return find(title)

    n = notify(0, "Banner Alpha")
    wait(lambda: shown("Banner Alpha"), "mapped banner")
    key("B")
    assert active("focusAB")
    assert notify(n, "Banner Beta") == n
    wait(lambda: shown("Banner Beta"), "mapped replacement")
    key("C")
    assert active("focusABC")
    con.call_sync(
        svc,
        path,
        svc,
        "CloseNotification",
        GLib.Variant("(u)", (n,)),
        None,
        Gio.DBusCallFlags.NONE,
        1800,
        None,
    )
    key("D")
    assert active("focusABCD")
    assert not lost, lost
    events.deregister("object:state-changed:focused")
    report["notification_arrival_replace_close"] = {
        "original_entry": True,
        "typed": "focusABCD",
        "observed_focus_losses": len(lost),
    }
    key("-k", "Escape")
    command(b / "mosaic-files", root / "fixtures")

    def fixture_row():
        item = find("Release sample.zip")
        if item:
            r = item.get_extents(Atspi.CoordType.WINDOW)
            if r.width > 4 and r.height > 4:
                return r
        return None

    click_at(wait(fixture_row, "selectable test row"))
    accent_counts = []
    for color in ("#FC8439", "#41E7B2"):
        command(b / "shellctl", "config", "set", f"theme.accent='{color}'")
        rgb = bytes.fromhex(color[1:])

        def colored():
            # Exclude the shell panel/dock; count actual app pixels in the custom
            # accent and the shared selection tint on the selected row.
            img = command("grim", "-t", "ppm", "-")
            _, dim, _, raw = img.split(b"\n", 3)
            w, h = map(int, dim.split())
            lo, hi = 75 * w * 3, (h - 100) * w * 3
            selected = bytes(
                (a * 80 + b * 20 + 50) // 100 for a, b in zip((53, 58, 70), rgb)
            )
            colors = {rgb, selected}
            return sum(raw[i : i + 3] in colors for i in range(lo, hi, 3))

        accent_counts.append(
            wait(
                lambda: n if (n := colored()) >= 8 else None, "Files live custom accent"
            )
        )
    report["two_explicit_accents_in_open_files"] = accent_counts
    report["palette_samples"] = {"files": True}
    # A nested write has no event on the displayed parent directory. No F5,
    # reopening or redraw request is allowed between these two measurements.
    parent = root / "fixtures/size-study"
    indexed = parent / "Indexed folder"
    deep = indexed / "nested/deep"
    deep.mkdir(parents=True)
    file = deep / "sample"
    file.write_bytes(b"a" * 100)
    command(b / "mosaic-files", parent)
    node = wait(lambda: find("Indexed folder"), "visible test folder")
    cache = root / "cache/mosaic-files/folder-sizes.json"

    def cached():
        if cache.exists():
            for record in json.loads(cache.read_text())["entries"]:
                if bytes(record["path"]) == os.fsencode(indexed):
                    return record["bytes"]

    def allocated():
        return sum(x.lstat().st_blocks * 512 for x in (indexed, *indexed.rglob("*")))

    def row_frame():
        r = node.get_extents(Atspi.CoordType.WINDOW)
        return command(
            "grim", "-t", "ppm", "-g", f"0,{max(0, r.y)} 1280x{max(1, r.height)}", "-"
        )

    wait(lambda: cached() == allocated(), "cold folder index", 7)
    before = cached()
    time.sleep(0.12)
    old_frame = row_frame()
    file.write_bytes(b"b" * 65536)
    wait(
        lambda: cached() == allocated() and cached() > before,
        "nested change without refresh",
        7,
    )
    wait(
        lambda: row_frame() != old_frame,
        "visible folder row changed without refreshing",
        5,
    )
    report["live_nested_folder_allocated_bytes"] = [before, cached()]
    stop(files)
    for name, args in [
        ("settings", ["--page", "personalization"]),
        ("task-manager", ["--page", "performance"]),
        ("archive", []),
        ("share-picker", []),
    ]:
        mode("dark")
        p = launch(b / ("mosaic-" + name), *args)
        colors = [picture(p, "dark")]
        mode("light")
        colors.append(picture(p, "light"))
        mode("dark")
        colors.append(picture(p, "dark"))
        report["palette_samples"][name] = colors
        stop(p)
    (root / "report.json").write_text(json.dumps(report, indent=2))
    print(json.dumps(report), flush=True)
