"""NixOS: python3 files_home_selection_smoke.py OUT_DIR MOSAIC_FILES [POINTER_FIXTURE].
Real GTK/Wayland/AT-SPI check. Creates a private HOME and compositor; never sends
input to the desktop session. Requires bwrap, labwc, grim, gdbus, a11y registry.
"""

import ast
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tempfile
import time

out, binary = map(lambda s: Path(s).resolve(), sys.argv[1:3])
assert out.is_dir() and binary.is_file() and os.getuid() != 0
root = Path(tempfile.mkdtemp(prefix="mosaic-files-ui-", dir=out))
print("fixture:", root, flush=True)
for name in ("runtime", "home", "config", "cache", "share", "state", "empty", "labwc"):
    (root / name).mkdir(mode=0o700)
home = root / "home"
folder = home / "test-rows"
folder.mkdir()
names = ["alpha.txt", "bravo.txt", "charlie.txt", "delta.txt"]
for name in names:
    (folder / name).write_text(name)
spec = 'XDG_PICTURES_DIR="$HOME/Media/My pictures"\nXDG_MUSIC_DIR="$HOME/"\n'
(root / "config/user-dirs.dirs").write_text(spec)
(root / "labwc/rc.xml").write_text(
    '<labwc_config><windowRules><windowRule identifier="org.mosaic.Files"><action name="ToggleFullscreen"/></windowRule></windowRules></labwc_config>'
)
(root / "labwc/autostart").write_text("")
(root / "labwc/environment").write_text("")
addr = "unix:path=" + str(root / "runtime/bus")
(root / "session.conf").write_text(
    "<busconfig><type>session</type><auth>EXTERNAL</auth><listen>"
    + addr
    + '</listen><policy context="default"><allow send_destination="*"/><allow receive_sender="*"/><allow own="*"/></policy></busconfig>'
)
base = Path("/run/current-system/sw")
env = dict(
    PATH=str(base / "bin"),
    HOME=str(home),
    LANG="C.UTF-8",
    MOSAIC_LANGUAGE="ru",
    XDG_CONFIG_HOME=str(root / "config"),
    XDG_CONFIG_DIRS=str(root / "empty"),
    XDG_CACHE_HOME=str(root / "cache"),
    XDG_RUNTIME_DIR=str(root / "runtime"),
    XDG_STATE_HOME=str(root / "state"),
    XDG_DATA_HOME=str(root / "share"),
    XDG_DATA_DIRS=str(base / "share"),
    DBUS_SESSION_BUS_ADDRESS=addr,
    DBUS_SYSTEM_BUS_ADDRESS=addr,
    WAYLAND_DISPLAY="wayland-0",
    GSK_RENDERER="cairo",
    GDK_BACKEND="wayland",
    WLR_BACKENDS="headless",
    WLR_LIBINPUT_NO_DEVICES="1",
    WLR_RENDERER="pixman",
    WLR_HEADLESS_OUTPUTS="1",
    GTK_A11Y="atspi",
    AT_SPI_BUS_ADDRESS=addr,
    GTK_USE_PORTAL="0",
    GSETTINGS_BACKEND="memory",
)
sandbox = [
    shutil.which("bwrap") or "bwrap",
    "--die-with-parent",
    "--unshare-pid",
    "--unshare-net",
    "--ro-bind",
    "/",
    "/",
    "--dev",
    "/dev",
    "--proc",
    "/proc",
    "--bind",
    str(root),
    str(root),
    "--",
]
children = []
logs = []


def tool(name, store_glob):
    return shutil.which(name, path=env["PATH"]) or str(next(Path("/nix/store").glob(store_glob)))


def spawn(args, label, pipe=False):
    log = (root / (label + ".log")).open("wb")
    logs.append(log)
    proc = subprocess.Popen(
        args,
        env=env,
        stdin=subprocess.PIPE if pipe else None,
        stdout=subprocess.PIPE if pipe else log,
        stderr=log,
        text=pipe,
    )
    children.append(proc)
    return proc


def wait(fn):
    stop = time.monotonic() + 12
    while time.monotonic() < stop:
        if result := fn():
            return result
        assert all(p.poll() is None for p in children), [
            (p.args[0], p.returncode) for p in children
        ]
        time.sleep(0.09)
    raise AssertionError("wait timed out: " + str(fn))


def bus(dest, path, method, *args):
    p = subprocess.run(
        [
            "gdbus",
            "call",
            "--address",
            addr,
            "--dest",
            dest,
            "--object-path",
            path,
            "--method",
            method,
            *args,
        ],
        env=env,
        text=True,
        capture_output=True,
        timeout=5,
    )
    assert p.returncode == 0, (method, p.stderr)
    return ast.literal_eval(re.sub(r"\b(objectpath|uint32|int32) |@[a-z0-9()]+ ", "", p.stdout))[0]


def snapshot():
    origin = "/org/a11y/atspi/accessible/root"
    nodes = [origin]
    seen = {origin}
    for path in nodes:
        for dest, child in at(path, "Accessible.GetChildren"):
            if dest == owner and child not in seen and len(nodes) < 600:
                nodes.append(child)
                seen.add(child)
    return {entry[0][1]: entry for entry in at("/org/a11y/atspi/cache", "Cache.GetItems")}


def rect(path):
    return at(path, "Component.GetExtents", "1")  # WINDOW relative; test window is fullscreen


def screen():
    raw = subprocess.check_output(
        ["grim", "-t", "ppm", "-o", "HEADLESS-1", "-"], env=env, timeout=5
    )
    hdr = re.match(rb"P6\s+(\d+)\s+(\d+)\s+255\s", raw)
    assert hdr is not None
    w, h = map(int, hdr.groups())
    data = raw[hdr.end() :]
    assert len(data) == w * h * 3
    return w, h, lambda x, y: data[(y * w + x) * 3 : (y * w + x) * 3 + 3]


try:
    spawn(["dbus-daemon", "--nofork", "--config-file=" + str(root / "session.conf")], "dbus")
    wait(lambda: (root / "runtime/bus").is_socket())
    spawn([tool("at-spi2-registryd", "*-at-spi2-core-*/libexec/at-spi2-registryd")], "registry")
    spawn(["labwc", "-C", str(root / "labwc")], "labwc")
    wait(lambda: (root / "runtime/wayland-0").is_socket())
    spawn([*sandbox, str(binary)], "files")
    wait(
        lambda: (
            (home / "Desktop").is_dir()
            and (home / "Downloads").is_dir()
            and (home / "Videos").is_dir()
            and (home / "Media/My pictures").is_dir()
        )
    )
    assert not (home / "Pictures").exists() and not (home / "Music").exists()
    assert (
        not (home / "Documents").exists() and (root / "config/user-dirs.dirs").read_text() == spec
    )
    owner = wait(
        lambda: bus(
            "org.a11y.atspi.Registry",
            "/org/a11y/atspi/accessible/root",
            "org.a11y.atspi.Accessible.GetChildren",
        )
    )[0][0]

    def at(path, method, *args):
        return bus(owner, path, "org.a11y.atspi." + method, *args)

    time.sleep(0.4)
    home_tree = snapshot()

    def heading(name):
        return next((p, e) for p, e in home_tree.items() if e[6] == name and e[7] == 83)

    a, ea = heading("Избранное")
    b, eb = heading("Недавние файлы")
    assert ea[2] == eb[2] and ea[3] < eb[3] and rect(a)[1] < rect(b)[1]
    card_path = next(
        p
        for p, e in home_tree.items()
        if e[6] == "Изображения" and e[7] == 43 and e[8] == "~/Media/My pictures"
    )
    assert 52 <= rect(card_path)[3] <= 70, rect(card_path)
    print(
        "PASS Home: accessible Favorites precedes Recent files; compact card; XDG defaults, custom and disabled directories.",
        flush=True,
    )
    subprocess.run([*sandbox, str(binary), str(folder)], env=env, check=True, timeout=8)
    time.sleep(0.4)
    table = snapshot()

    # Find the row by walking up from each displayed file name; avoid stale
    # accessible objects from the hidden Home tab or header.
    def labeled_row(name):
        for p, e in table.items():
            if e[6] != name:
                continue
            ancestor = p
            for _ in range(8):
                if ancestor not in table:
                    break
                item = table[ancestor]
                if item[7] == 90:
                    return ancestor  # ATSPI_ROLE_TABLE_ROW
                ancestor = item[2][1]
        raise AssertionError("missing row: " + name)

    rows = [labeled_row(n) for n in names]
    boxes = [rect(p) for p in rows]
    print("row boxes:", boxes, flush=True)
    assert min(h for x, y, w, h in boxes) >= 42 and all(w > 400 for x, y, w, h in boxes)
    selected = lambda i: bool(at(rows[i], "Accessible.GetState")[0] & (1 << 23))
    width, height, _ = screen()
    pointer = (
        str(Path(sys.argv[3]).resolve())
        if len(sys.argv) > 3
        else tool("mosaic-pointer-fixture", "*mosaic-pointer-fixture*/bin/mosaic-pointer-fixture")
    )
    proc = spawn([pointer, str(width), str(height)], "pointer", pipe=True)

    def pt(command):
        proc.stdin.write(command + "\n")
        proc.stdin.flush()
        assert proc.stdout.readline().strip() == "ok"

    def move(x, y):
        pt(f"move {x} {y}")
        time.sleep(0.12)

    def down():
        pt("button 272 1")

    def up():
        pt("button 272 0")

    x, y, w, h = boxes[0]
    # Far edge, 3 pixels below the top, far away from text/icons.
    move(x + w - 4, y + 3)
    down()
    up()
    wait(lambda: selected(0))
    rx, ry, rw, rh = boxes[-1]
    blank_y = ry + rh + 35
    move(x + w - 30, blank_y)
    down()
    up()
    wait(lambda: not selected(0))
    # Sample outside the band itself. A color change here proves the entire
    # row responds, not just the translucent native rectangle.
    probe_x = x + w // 3
    y2 = boxes[1][1] + boxes[1][3] // 2
    y3 = boxes[2][1] + boxes[2][3] // 2
    move(x + w - 30, blank_y)
    time.sleep(0.28)
    _, _, base_pixel = screen()
    down()
    move(x + w - 55, blank_y - 7)
    move(x + w - 90, y2)
    time.sleep(0.35)
    _, _, during = screen()
    assert during(probe_x, y2) != base_pixel(probe_x, y2) and during(probe_x, y3) != base_pixel(
        probe_x, y3
    ), "held button: rows did not highlight"
    move(x + w - 90, y3)
    time.sleep(0.35)
    _, _, shrunk = screen()
    assert shrunk(probe_x, y2) == base_pixel(probe_x, y2) and shrunk(probe_x, y3) == during(
        probe_x, y3
    ), "held button: retreat did not unhighlight row"
    up()
    wait(lambda: not selected(1) and selected(2) and selected(3))
    print(
        "PASS Table: far-edge hit, >=42px rows, row-wide highlight grows/shrinks before release; correct AT-SPI selection after release.",
        flush=True,
    )
    subprocess.run(
        [
            "gdbus",
            "call",
            "--session",
            "--dest",
            "org.mosaic.Files",
            "--object-path",
            "/org/mosaic/Files/window/1",
            "--method",
            "org.gtk.Actions.Activate",
            "view-icons",
            "[]",
            "{}",
        ],
        env=env,
        check=True,
        timeout=5,
        stdout=subprocess.DEVNULL,
    )
    time.sleep(0.5)
    icons = snapshot()
    tiles = [
        next(
            p
            for p, e in icons.items()
            if e[6] == n and e[7] == 56 and icons.get(e[2][1], [None] * 8)[7] == 55
        )
        for n in names
    ]
    geom = [rect(p) for p in tiles]
    print("icon boxes:", geom, flush=True)
    assert all(t[1] == geom[0][1] for t in geom), "expected single row of four icons"
    x, y, w, h = geom[1]
    dx, dy, dw, dh = geom[-1]
    bottom = dy + dh + 36
    move(dx + dw // 2, bottom)
    down()
    up()
    wait(lambda: not any(at(t, "Accessible.GetState")[0] & (1 << 23) for t in tiles))
    time.sleep(0.28)
    _, _, base_pixel = screen()
    down()
    move(dx + dw // 2 - 10, bottom - 10)
    move(x + w // 2, y + h - 10)
    time.sleep(0.3)
    _, _, during = screen()
    # Tile surface far above the rectangle and away from the icon glyph.
    sx, sy = x + 12, y + 15
    assert during(sx, sy) != base_pixel(sx, sy), "held button: grid tile failed to highlight"
    cx, cy, cw, ch = geom[2]
    move(cx + cw // 2, cy + ch - 10)
    time.sleep(0.3)
    _, _, shrunk = screen()
    assert shrunk(sx, sy) == base_pixel(sx, sy)
    up()
    wait(
        lambda: all(
            bool(at(t, "Accessible.GetState")[0] & (1 << 23)) == (i >= 2)
            for i, t in enumerate(tiles)
        )
    )
    print(
        "PASS Grid: approaching/receding live highlighting before release and verified final AT-SPI group.",
        flush=True,
    )

finally:
    # Let each client (including the bwrap supervisor) exit before taking away
    # its Wayland display or D-Bus service. Simultaneous termination races the
    # GIO name-lost callback and is not representative of normal window use.
    for p in reversed(children):
        if p.poll() is None:
            p.terminate()
        try:
            p.wait(timeout=3)
        except subprocess.TimeoutExpired:
            p.kill()
            p.wait(timeout=3)
    for f in logs:
        f.close()
    if (root / "files.log").exists():
        log = (root / "files.log").read_text(errors="replace")
        assert "Gtk-CRITICAL" not in log and "panicked at" not in log, log
