"""NixOS: python3 files_home_selection_smoke.py OUT_DIR MOSAIC_FILES [POINTER_FIXTURE].
Real GTK/Wayland/AT-SPI check. Creates a private HOME and compositor; never sends
input to the desktop session. Requires bwrap, labwc, grim, gdbus, a11y registry.
"""

import argparse
import ast
from datetime import datetime, timezone
import os
from pathlib import Path
import re
import shutil
import subprocess
import tempfile
import time

import files_system_search

parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument("out", type=Path)
parser.add_argument("binary", type=Path)
parser.add_argument("pointer", type=Path, nargs="?")
parser.add_argument("--narrow-light", action="store_true", help="430px light layout and compact table check")
parser.add_argument("--system-search", action="store_true", help="check the live system search on a synthetic mount")
parser.add_argument("--crumb-layout", action="store_true", help="private root, long breadcrumb and icon alignment regression")
parser.add_argument("--layout-hidpi", action="store_true", help="run the breadcrumb regression on a 2x monitor")
parser.add_argument("--trash-selection", action="store_true", help="real GVfs selected deletion inside the private mount namespace")
parser.add_argument("--metadata-only", action="store_true", help="folder has no aggregate size or background cache")
parser.add_argument("--global-view", action="store_true", help="global folder presentation, existing/new tabs and process restart")
args = parser.parse_args()
assert not args.layout_hidpi or (args.crumb_layout and not args.narrow_light)
out, binary = args.out.resolve(), args.binary.resolve()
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
# Only synthetic data may appear on the dashboard or reach the screenshots.
pinned = home / "Pinned fixture"
pinned.mkdir()
(root / "config/mosaic-files").mkdir()
(root / "config/mosaic-files/bookmarks.toml").write_text(f'folders=["{pinned}"]\n')
when = datetime.now(timezone.utc).isoformat()
(root / "share/recently-used.xbel").write_text(
    f'<xbel version="1.0" xmlns:bookmark="http://www.freedesktop.org/standards/desktop-bookmarks" '
    f'xmlns:mime="http://www.freedesktop.org/standards/shared-mime-info">'
    f'<bookmark href="{(folder / names[0]).as_uri()}" added="{when}" modified="{when}" visited="{when}">'
    '<info><metadata owner="http://freedesktop.org"><mime:mime-type type="text/plain"/>'
    f'<bookmark:applications><bookmark:application name="Fixture" exec="fixture %u" modified="{when}" count="1"/>'
    '</bookmark:applications></metadata></info></bookmark></xbel>'
)
spec = 'XDG_PICTURES_DIR="$HOME/Media/My pictures"\nXDG_MUSIC_DIR="$HOME/"\n'
(root / "config/user-dirs.dirs").write_text(spec)
(root / "labwc/rc.xml").write_text(
    '<labwc_config><windowRules><windowRule identifier="org.mosaic.Files"><action name="ToggleFullscreen"/></windowRule></windowRules></labwc_config>'
)
(root / "labwc/autostart").write_text("")
(root / "labwc/environment").write_text("")
if args.narrow_light:
    cfg = root / "config/mosaic-shell"
    cfg.mkdir()
    (cfg / "config.toml").write_text("schema_version=2\nrevision=1\npins=[]\n[theme]\nmode='light'\n")
addr = "unix:path=" + str(root / "runtime/bus")
(root / "session.conf").write_text(
    "<busconfig><type>session</type><auth>EXTERNAL</auth><listen>"
    + addr
    + '</listen><policy context="default"><allow send_destination="*"/><allow receive_sender="*"/><allow own="*"/></policy></busconfig>'
)
base = Path("/run/current-system/sw")
adwaita = sorted(Path("/nix/store").glob("*-adwaita-icon-theme-*/share"))[:1]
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
    XDG_DATA_DIRS=os.pathsep.join(map(str, [base / "share", *adwaita])),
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
files_command = files_system_search.sandbox_for(root, binary, args.system_search)
if args.trash_selection:
    gvfs = next(path.parents[1] for path in sorted(Path("/nix/store").glob("*-gvfs-*/libexec/gvfsd")) if (path.parents[1] / "lib/gio/modules/libgvfsdbus.so").exists())
    env["GIO_EXTRA_MODULES"] = str(gvfs / "lib/gio/modules")
    env["GVFS_DISABLE_FUSE"] = "1"
if args.metadata_only:
    from files_selection_regression import monitor_directory_opens
    measured = folder / "Nested fixture"
    (measured / "deeper").mkdir(parents=True)
    (measured / "deeper/data.bin").write_bytes(b"fixture" * 1000)
    verify_no_walk = monitor_directory_opens(folder)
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
    # A fading popover may vanish between GetChildren on its parent and
    # traversal of the child. Ignore only the vanished child, not bus failures.
    if (p.returncode and method == "org.a11y.atspi.Accessible.GetChildren"
            and ("Object does not exist at path" in p.stderr
                 or (path.startswith("/org/mosaic/Files/a11y/")
                     and "org.freedesktop.DBus.Error.UnknownMethod" in p.stderr
                     and "No such interface" in p.stderr and "org.a11y.atspi.Accessible" in p.stderr))):
        return []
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
    if args.narrow_light:
        subprocess.run([tool("wlr-randr", "*-wlr-randr-*/bin/wlr-randr"), "--output",
                        "HEADLESS-1", "--custom-mode", "430x700@60Hz"], env=env, check=True, timeout=5)
    if args.layout_hidpi:
        subprocess.run([tool("wlr-randr", "*-wlr-randr-*/bin/wlr-randr"), "--output",
                        "HEADLESS-1", "--custom-mode", "2136x1800@60Hz", "--scale", "2"],
                       env=env, check=True, timeout=5)
    keyboard = tool("wtype", "*-wtype-*/bin/wtype")
    spawn([keyboard, "-s", "180000"], "keyboard")
    if args.trash_selection:
        # The daemon, its mount helpers and the Files GTK client must not see real home directories or mount trash.
        ns = files_command[:files_command.index("--")]
        spawn([*ns, "--", str(gvfs / "libexec/gvfsd"), "--no-fuse"], "private-gvfs")
        wait(lambda: "org.gtk.vfs.Daemon" in subprocess.check_output(["gdbus", "call", "--address", addr, "--dest", "org.freedesktop.DBus", "--object-path", "/org/freedesktop/DBus", "--method", "org.freedesktop.DBus.ListNames"], env=env, text=True, timeout=3))
        inventory = lambda: set(subprocess.check_output([*ns, "--", str(base / "bin/gio"), "list", "trash:///"], env=env, text=True, timeout=8).splitlines())
        assert not inventory(), "synthetic trash must start empty"
        canary = home / "canary"
        canary.write_text("keep")
        keep = folder / "keep.txt"
        keep.write_text("untouched")
        trash_dir = folder / "delete-directory"
        trash_dir.mkdir()
        (trash_dir / "nested").write_text("only fixture data")
        (trash_dir / "link").symlink_to(canary)
        targets = [folder / "alpha.txt", trash_dir, keep]
        subprocess.run([*ns, "--", str(base / "bin/gio"), "trash", *targets], env=env, check=True, timeout=8)
        assert inventory() == {p.name for p in targets}
    files = spawn([*files_command, *(["trash:///"] if args.trash_selection else [str(folder)] if args.system_search or args.metadata_only or args.global_view else [])], "files")
    wait(
        lambda: (
            (home / "Desktop").is_dir()
            and (home / "Documents").is_dir()
            and (home / "Downloads").is_dir()
            and (home / "Videos").is_dir()
            and (home / "Media/My pictures").is_dir()
        )
    )
    assert not (home / "Pictures").exists() and not (home / "Music").exists()
    assert (root / "config/user-dirs.dirs").read_text() == spec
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
    def capture(name):
        subprocess.run(["grim", "-o", "HEADLESS-1", str(root / (name + ".png"))],
                       env=env, check=True, timeout=5)

    def activate(path):
        result = subprocess.run(["gdbus", "call", "--address", addr, "--dest", owner,
                                 "--object-path", path, "--method", "org.a11y.atspi.Action.DoAction", "0"],
                                env=env, text=True, capture_output=True, check=True, timeout=5)
        assert "true" in result.stdout, result.stdout

    if args.global_view:
        from files_global_view import check
        def restart(path):
            global files, owner
            files.wait(timeout=8)
            children.remove(files)
            old_owner = owner
            files = spawn([*files_command, str(path)], "files-restart")
            def new_owner():
                for dest, _ in bus("org.a11y.atspi.Registry", "/org/a11y/atspi/accessible/root",
                                   "org.a11y.atspi.Accessible.GetChildren"):
                    if dest != old_owner:
                        return dest
                return None
            owner = wait(new_owner)
        check(folder, env, snapshot, rect, wait, keyboard, files_command, restart, activate, tool, spawn, screen)
        raise SystemExit(0)

    if args.trash_selection or args.metadata_only:
        from files_selection_regression import check
        check(args.trash_selection, inventory if args.trash_selection else None, verify_no_walk if args.metadata_only else None, folder, root, env, snapshot, rect, at, wait, activate, capture, screen, tool, spawn, keyboard)
        raise SystemExit(0)

    if args.crumb_layout:
        from files_crumb_layout import check
        check(folder, files_command, env, snapshot, rect, wait, activate, capture, screen)
        raise SystemExit(0)

    if args.system_search:
        files_system_search.check(snapshot, at, activate, wait, keyboard, env)
        raise SystemExit(0)

    capture("home")
    home_tree = snapshot()

    def choice(name):
        return next(p for p, e in home_tree.items() if e[6] == name and e[7] == 62)  # real grouped toggle, not a sidebar or text label

    choices = [choice(x) for x in ("Недавние", "Избранное", "Общий доступ")]
    checked = lambda p: bool(at(p, "Accessible.GetState")[0] & (1 << 20))  # PRESSED
    assert [checked(c) for c in choices] == [True, False, False]
    file_button = next(p for p, e in home_tree.items() if e[6] == names[0] and e[7] == 43)
    assert "~/test-rows" in home_tree[file_button][8]
    assert any(e[6] == "Дата доступа" for e in home_tree.values())
    activate(choices[1])
    wait(lambda: checked(choices[1]))
    assert any(e[6] == "Pinned fixture" and e[8].startswith("~/Pinned fixture") for e in snapshot().values())
    activate(choices[2])
    wait(lambda: checked(choices[2]))
    assert any("Сетевой доступ" in e[6] for e in snapshot().values())
    activate(choices[0])
    wait(lambda: checked(choices[0]))
    card_path = next(
        p
        for p, e in home_tree.items()
        if e[6] == "Изображения" and e[7] == 43 and e[8] == "~/Media/My pictures"
    )
    assert 52 <= rect(card_path)[3] <= 70, rect(card_path)
    print(
        "PASS Home: three working accessible Home tabs; real recent and pinned paths; compact card; XDG defaults, custom and disabled directories.",
        flush=True,
    )
    subprocess.run([*files_command, str(folder)], env=env, check=True, timeout=8)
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
    # Same fixture, GTK version, default text scale and font as pre-bc120585:
    # those compact rows must not become a 42px invitation to right-click.
    assert all(w > 400 for x, y, w, h in boxes)
    selected = lambda i: bool(at(rows[i], "Accessible.GetState")[0] & (1 << 23))
    width, height, _ = screen()
    pointer = (
        str(args.pointer.resolve())
        if args.pointer
        else tool("mosaic-pointer-fixture", "*mosaic-pointer-fixture*/bin/mosaic-pointer-fixture")
    )
    # Aim at pixel centres, not the ambiguous integer boundary after Wayland's
    # absolute-coordinate normalization and conversion to fixed point.
    proc = spawn([pointer, str(2 * width), str(2 * height)], "pointer", pipe=True)

    def pt(command):
        proc.stdin.write(command + "\n")
        proc.stdin.flush()
        assert proc.stdout.readline().strip() == "ok"

    def move(x, y):
        pt(f"move {2*x+1} {2*y+1}")
        time.sleep(0.12)

    def down():
        pt("button 272 1")

    def up():
        pt("button 272 0")

    x, y, w, h = boxes[0]
    def secondary():
        pt("button 273 1")
        pt("button 273 0")

    def escape():
        subprocess.run([tool("wtype", "*-wtype-*/bin/wtype"), "-s", "150", "-k", "Escape"],
                       env=env, check=True, timeout=5)
        time.sleep(0.18)

    def has_button(label):
        return any(e[6] == label and e[7] == 43 for e in snapshot().values())

    def copy_from_menu(expected):
        # Activate the menu's own command, then read the PRIVATE Wayland
        # clipboard, proving the action targets this exact entry.
        path = next(p for p, e in snapshot().items() if e[6] == "Копировать путь" and e[7] == 43)
        g = subprocess.run(["gdbus", "call", "--address", addr, "--dest", owner, "--object-path", path,
                            "--method", "org.a11y.atspi.Action.DoAction", "0"], env=env,
                           capture_output=True, check=True, text=True, timeout=5)
        assert "true" in g.stdout
        paste = tool("wl-paste", "*-wl-clipboard-*/bin/wl-paste")
        assert wait(lambda: subprocess.run([paste, "-n", "-t", "text"], env=env, text=True,
                                            capture_output=True, timeout=5).stdout == expected)
        wait(lambda: not has_button("Копировать путь"))
    capture("table")
    # Establish row focus through native input, navigate without the pointer,
    # then use each standard GTK context key. Never call a synthetic menu action.
    move(x + 45, y + h // 2)
    down()
    up()
    for i, chord in [(1, ["-M", "shift", "-k", "F10", "-m", "shift"]),
                     (2, ["-k", "Menu"])]:
        subprocess.run([keyboard, "-k", "Down"], env=env, check=True, timeout=5)
        wait(lambda: selected(i))
        subprocess.run([keyboard, *chord], env=env, check=True, timeout=5)
        assert has_button("Копировать путь"), ("keyboard context absent", chord, names[i])
        copy_from_menu(str(folder / names[i]))
    # Add a second adjacent row with the keyboard. Menu must retain both entries.
    subprocess.run([keyboard, "-M", "shift", "-k", "Down", "-m", "shift"], env=env, check=True, timeout=5)
    wait(lambda: selected(2) and selected(3))
    subprocess.run([keyboard, "-k", "Menu"], env=env, check=True, timeout=5)
    assert has_button("Копировать путь")
    copy_from_menu("\n".join(str(folder / name) for name in names[2:]))
    print("PASS keyboard file context: Shift+F10, Menu and range selection; exact private paths.", flush=True)

    # Start with whitespace, not the label. GTK's native cells have padding
    # and there's an actual spacer column after Size. Neither is empty folder.
    for i, dx, dy in [(1, w - 4, 2), (2, 4, h - 2),
                      (0, w // 2, h - 2), (3, 42, h // 2)]:
        move(x + dx, boxes[i][1] + dy)
        secondary()
        time.sleep(0.35)
        assert has_button("Копировать путь"), ("file context absent", i, dx, dy)
        assert [j for j in range(len(rows)) if selected(j)] == [i]
        if i == 1:
            capture("row-context")
        copy_from_menu(str(folder / names[i]))
    # Consecutive realized row allocations share an exact edge. The final
    # logical pixel above and the first pixel below must resolve independently.
    for i in range(len(rows) - 1):
        boundary = boxes[i][1] + boxes[i][3]
        assert boundary == boxes[i + 1][1]
        for target, py in [(i, boundary - 1), (i + 1, boundary)]:
            move(x + w - 24, py)
            secondary()
            wait(lambda: has_button("Копировать путь"))
            assert [j for j in range(len(rows)) if selected(j)] == [target], (target, py)
            copy_from_menu(str(folder / names[target]))
    print("PASS exact adjacent row boundaries: both sides of all three edges.", flush=True)
    # Real whitespace beneath the final row must retain folder commands.
    move(x + w - 10, boxes[-1][1] + h + 24)
    secondary()
    assert has_button("Новый файл…") and not has_button("Копировать путь")
    escape()
    move(x + w // 2, boxes[-1][1] + h + 24)
    down()
    up()
    assert [r[3] for r in boxes] == [28] * len(rows), boxes
    print("PASS secondary button: outer/right, left, cell padding and name; exact targets, background menu, stable 28px rows.", flush=True)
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
        "PASS Table: far-edge selection, row-wide highlight grows/shrinks before release; correct AT-SPI selection after release.",
        flush=True,
    )
    # Holding the secondary button on an already selected row must retain
    # the group; right-clicking a different row must target only that file.
    move(x + w - 24, y3)
    secondary()
    assert has_button("Копировать путь") and selected(2) and selected(3)
    escape()
    # Blank folder space is not part of the selection's context target.
    assert selected(2) and selected(3)
    move(x + w // 2, blank_y)
    secondary()
    wait(lambda: has_button("Новый файл…"))
    assert not has_button("Копировать путь")
    escape()
    print("PASS selected rows retain group commands; true background shows folder commands.", flush=True)
    # Click outside once to dismiss a popover if the compositor consumed Escape.
    move(x + w // 2, blank_y)
    down()
    up()
    # Exercise actual keyboard access, not an AT-SPI synthesized focus event.
    subprocess.run([keyboard, "-M", "ctrl", "-k", "l", "-m", "ctrl"], env=env, check=True, timeout=5)
    def focused_entry():
        return next((p for p, e in snapshot().items()
                     if e[6] == "Путь к папке" and (at(p, "Accessible.GetState")[0] & (1 << 12))), None)
    focus = wait(focused_entry)
    assert rect(focus)[2] > 45
    capture("address-keyboard")
    escape()
    if args.narrow_light:
        assert screen()[:2] == (430, 700)
        print("PASS 430px light: compact table, row menu, keyboard address entry and Home.", flush=True)
        raise SystemExit(0)

    from files_list_modes import check_list_modes

    def choose_view(title):
        subprocess.run([keyboard, "-M", "alt", "-k", "v", "-m", "alt"], env=env, check=True, timeout=5)
        entry = wait(lambda: next((p for p, e in snapshot().items()
                                   if e[6] == title and e[7] == 43 and rect(p)[2] > 0), None))
        activate(entry)
        wait(lambda: not has_button(title))

    check_list_modes(names, choose_view, snapshot, rect, wait)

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
        assert not any(error in log for error in ("Gtk-CRITICAL", "Theme parser error", "panicked at")), log
