"""Black-box Files DnD: private Wayland pointer, AT-SPI geometry and real file bytes."""
import json
from pathlib import Path
import select
import subprocess
import time

from gi.repository import Gio, GLib

from files_dnd_evidence import CaseResults, DndMatrixFailure, keyboard_report, protocol_report, target_chain


def run(args, env, root, children, logs, wait):
    # Preserve the original failing assertion even if a diagnostic query fails.
    evidence = {}
    try:
        _run(args, env, root, children, logs, wait, evidence)
    except DndMatrixFailure:
        raise  # Each failed case already printed its own evidence.
    except Exception:
        emit_evidence(evidence)
        raise


def emit_evidence(evidence):
    for name, observe in evidence.items():
        try:
            value = observe()
        except Exception as error:
            value = {"diagnostic_error": str(error)}
        print("FILES_DND_DIAGNOSTIC", json.dumps({name: value}, ensure_ascii=False), flush=True)


def _run(args, env, root, children, logs, wait, evidence):
    env = dict(env, MOSAIC_LANGUAGE="en")
    pref = Path(env["XDG_CONFIG_HOME"]) / "mosaic-files"
    pref.mkdir(exist_ok=True)
    (pref / "language").write_text("en\n")
    base = root / "home" / "dnd-fixtures"
    base.mkdir()
    report = Path(args.report)
    # Each case has a fresh parent: the ancestor crumb is visible even on deep paths.
    cases = {}
    for case in ("details", "grid", "crumb", "details-crumb", "ctrl", "cancel", "invalid", "current", "unselected"):
        parent = base / ("ancestor-" + case)
        folder = parent / ("source-" + case)
        target = folder / ("target-" + case)
        target.mkdir(parents=True)
        for key in ("first", "second", "keep"):
            (folder / (case + "-" + key + ".dat")).write_bytes((case + ":" + key).encode() + b"\0\xff")
        cases[case] = parent, folder, target

    def spawn(command, name, pipe=False):
        log = (root / (name + ".log")).open("w+")
        logs.append(log)
        proc = subprocess.Popen(command, env=env, stderr=log,
                                stdout=subprocess.PIPE if pipe else log,
                                stdin=subprocess.PIPE if pipe else None, text=True)
        children.append(proc)
        return proc

    spawn([args.wtype, "-s", "180000"], "persistent-keyboard")
    # Only the tested application uses tracing. Keep the unfiltered trace in
    # the temporary fixture, not in vertical.py's list of logs to print.
    trace = root / "files-dnd-private.log"
    with trace.open("wb") as stream:
        app = subprocess.Popen([args.files_dnd, str(base)], stdout=stream, stderr=stream,
                               env=dict(env, WAYLAND_DEBUG="client", MOSAIC_FILES_DND_TRACE="1"))
    children.append(app)
    offset = 0
    evidence["protocol"] = lambda: protocol_report(trace, offset)
    evidence["process"] = lambda: {"returncode": app.poll()}
    bus = Gio.DBusConnection.new_for_address_sync(
        env["DBUS_SESSION_BUS_ADDRESS"],
        Gio.DBusConnectionFlags.AUTHENTICATION_CLIENT | Gio.DBusConnectionFlags.MESSAGE_BUS_CONNECTION,
        None, None)

    def call(owner, path, interface, name, sig=None, values=()):
        value = GLib.Variant(sig, values) if sig else None
        return bus.call_sync(owner, path, interface, name, value, None,
                             Gio.DBusCallFlags.NONE, 3000, None).unpack()

    origin = "/org/a11y/atspi/accessible/root"
    prefix = "org.a11y.atspi."
    def registered():
        assert app.poll() is None, "Mosaic Files exited"
        return call(prefix + "Registry", origin, prefix + "Accessible", "GetChildren")[0]
    owner = wait(registered)[0][0]
    wait(lambda: call("org.freedesktop.DBus", "/org/freedesktop/DBus", "org.freedesktop.DBus",
                      "NameHasOwner", "(s)", ("org.freedesktop.FileManager1",))[0])

    def at(path, interface, name, *args):
        return call(owner, path, prefix + interface, name, *args)[0]

    def snapshot():
        # GTK contributes descendants to its cache lazily. Walk the live tree; unmapped
        # tabs may remain cached, so only consider objects reachable from this tree.
        nodes = [origin]
        seen = {origin}
        for path in nodes:
            try:
                kids = at(path, "Accessible", "GetChildren")
            except GLib.Error as err:
                if (err.matches(Gio.dbus_error_quark(), Gio.DBusError.UNKNOWN_OBJECT)
                        or (err.matches(Gio.dbus_error_quark(), Gio.DBusError.UNKNOWN_METHOD)
                            and "No such interface" in str(err) and prefix + "Accessible" in str(err))):
                    continue
                raise
            for dest, child in kids:
                if dest == owner and child not in seen:
                    nodes.append(child)
                    seen.add(child)
        return {e[0][1]: e for e in at("/org/a11y/atspi/cache", "Cache", "GetItems") if e[0][1] in seen}

    def feedback(target, valid_text):
        tree = snapshot()
        for path, e in tree.items():
            if e[8] not in valid_text:
                continue
            visited = set()
            while path in tree and path not in visited:
                if path == target:
                    return True
                visited.add(path)
                path = tree[path][2][1]
        return False

    def rect(path):
        return at(path, "Component", "GetExtents", "(u)", (1,))  # window relative; Files fullscreen

    def find(name, view, crumb=False):
        def find_visible():
            tree = snapshot()
            for p, e in tree.items():
                if e[6] != name:
                    continue
                ancestors = [p]
                while tree[ancestors[-1]][2][1] in tree and tree[ancestors[-1]][2][1] not in ancestors:
                    ancestors.append(tree[ancestors[-1]][2][1])
                expected = 43 if crumb else (90 if view == "details" else 56)
                item = next((q for q in ancestors if tree[q][7] == expected), None)
                if item and (crumb or view != "details" or e[7] == 29):
                    label = rect(p)
                    area = rect(item)
                    if min(label[2:]) > 0 and min(area[2:]) > 0 and min(area[:2]) >= 0:
                        return item, label, area
            return None
        try:
            return wait(find_visible)
        except TimeoutError as err:
            raise AssertionError(f"unmapped {view} {'crumb' if crumb else 'entry'}: {name}") from err

    def key(*args_):
        subprocess.run([args.wtype, *args_], env=env, timeout=5, check=True)

    def capture(name):
        subprocess.run([args.grim, "-o", "HEADLESS-1", str(report.with_name(name + ".png"))],
                       env=env, check=True, timeout=5)

    # Real full-screen geometry rather than fixed coordinates or clicks on the user's display.
    head = subprocess.check_output([args.grim, "-t", "ppm", "-o", "HEADLESS-1", "-"], env=env, timeout=5)
    assert head.startswith(b"P6\n")
    width, height = map(int, head.split(b"\n", 2)[1].split())
    pointer = spawn([args.pointer, str(width), str(height)], "files-pointer", True)

    sent = []
    evidence["pointer"] = lambda: sent
    def send(command):
        pointer.stdin.write(command + "\n")
        pointer.stdin.flush()
        assert select.select([pointer.stdout], [], [], 3)[0] and pointer.stdout.readline().strip() == "ok"
        sent.append(command)

    def move(point):
        assert 0 <= point[0] < width and 0 <= point[1] < height, point
        send(f"move {point[0]} {point[1]}")

    def hit(item, view, crumb=False):
        _, (x, y, w, h), (rx, ry, rw, rh) = item
        if crumb:
            return rx + rw // 2, ry + rh // 2
        if view == "details":
            # 22px folder icon immediately to the left of the name in this view.
            return max(rx + 2, x - 15), y + h // 2
        return rx + rw // 2, ry + rh // 3

    def inventory(case):
        parent, _, _ = cases[case]
        return {str(p.relative_to(parent)): p.read_bytes() for p in parent.rglob("*") if p.is_file()}

    def observed_keys(case, *arguments):
        # Exclude raw wtype/Wayland logs from vertical.py's generic dump.
        # Only the modifier/Escape fixture process is traced, never other input.
        source = root / ("keyboard-" + case + ".log")
        begin = trace.stat().st_size
        with source.open("wb") as stream:
            proc = subprocess.Popen([args.wtype, *arguments], stdout=stream, stderr=stream,
                                    env=dict(env, WAYLAND_DEBUG="client"))
        children.append(proc)
        evidence["keyboard"] = lambda: {"requested": case, "exit": proc.poll(),
                                        "sender": keyboard_report(source, 0),
                                        "app": keyboard_report(trace, begin)}
        return proc

    def byte_map(items):
        return {name: data.hex() for name, data in items.items()}

    results = CaseResults()
    checks = {}
    for case in cases:
        offset = trace.stat().st_size
        sent.clear()
        for previous in ("atspi", "keyboard", "inventory"):
            evidence.pop(previous, None)
        evidence["case"] = lambda: case
        parent, src, dst = cases[case]
        view = "grid" if case in ("grid", "crumb", "ctrl") else "details"
        files = [src / (case + "-" + s + ".dat") for s in ("first", "second")]
        call("org.freedesktop.FileManager1", "/org/freedesktop/FileManager1",
             "org.freedesktop.FileManager1", "ShowItems", "(ass)", ([p.as_uri() for p in files], ""))
        # Wait for the new tab before changing the shared view preference.
        find(src.name, view, crumb=True)
        key("-M", "ctrl", "-k", "2" if view == "grid" else "1", "-m", "ctrl")
        rows = [find(p.name, view) for p in files]
        wait(lambda: all(at(row[0], "Accessible", "GetState")[0] & (1 << 23) for row in rows))
        anchor = find(case + "-keep.dat", view) if case == "unselected" else rows[0]
        if case in ("crumb", "details-crumb"):
            target = find(parent.name, view, crumb=True)
        elif case == "current":
            target = find(src.name, view, crumb=True)
        elif case == "invalid":
            target = find(case + "-keep.dat", view)
        else:
            target = find(dst.name, view)
        a = hit(anchor, view)
        z = hit(target, view, case in ("crumb", "details-crumb", "current"))
        def atspi_evidence():
            tree = snapshot()
            result = {"screen": (width, height), "source": anchor, "destination": target,
                      "source_point": a, "destination_point": z,
                      "selection": [target_chain(tree, r[0])[:1] for r in rows],
                      "source_chain": target_chain(tree, anchor[0]),
                      "target_chain": target_chain(tree, target[0]),
                      "hints": [dict(object=p, role=e[7], name=e[6], description=e[8])
                                for p, e in tree.items() if any(token in e[6] + e[8] for token in
                                                               ("Move to:", "Переместить в:"))][:16]}
            picks = []
            for p, e in tree.items():
                if e[2][1] == origin and any(i.rsplit(".", 1)[-1] == "Component" for i in e[5]):
                    try:
                        picked = at(p, "Component", "GetAccessibleAtPoint", "(iiu)", (*z, 1))
                        picks.append({"window": p, "extents": rect(p), "picked": picked,
                                      "chain": target_chain(tree, picked[1])})
                    except GLib.Error as error:
                        picks.append({"window": p, "diagnostic_error": str(error)})
            return dict(result, picks=picks)
        evidence["atspi"] = atspi_evidence
        before = inventory(case)
        move(a)
        time.sleep(.10)
        send("button 272 1")
        move((a[0] + 15, a[1]))
        time.sleep(.12)
        # Bind the modifier only after crossing the threshold, so Ctrl does not toggle the selection.
        modifier = None
        if case == "ctrl":
            modifier = observed_keys(case, "-M", "ctrl", "-s", "3500", "-m", "ctrl")
            # Assert the SENDER actually submitted Ctrl before the pointer
            # reached the target; this is not proof the client received it.
            wait(lambda: ("zwp_virtual_keyboard_v1.modifiers", [4, 0, 0, 0])
                 in evidence["keyboard"]()["sender"])
            time.sleep(.18)
        for i in range(1, 8):
            move((a[0] + (z[0] - a[0]) * i // 7, a[1] + (z[1] - a[1]) * i // 7))
            time.sleep(.055)
        time.sleep(.18)
        assert inventory(case) == before, f"{case}: hover changed the filesystem"
        target_name = parent.name if case in ("crumb", "details-crumb") else dst.name
        hints = {f"Move to: {target_name}", f"Переместить в: {target_name}"}
        if case in ("details", "grid", "crumb", "details-crumb", "cancel"):
            try:
                wait(lambda: feedback(target[0], hints))
            except TimeoutError as err:
                raise AssertionError(f"{case}: intended target has no accessible move hint for {target_name}") from err
            # Preserve the actual drag feedback for inspection; a screenshot is not an Orca speech test.
            capture(case + "-hover")
            assert tuple(rect(target[0])) == tuple(target[2]), f"{case}: drag feedback moved or resized its target"
            assert not (at(target[0], "Accessible", "GetState")[0] & (1 << 12)), "drag focused destination"
        if case == "cancel":
            assert observed_keys(case, "-k", "Escape").wait(timeout=5) == 0
        if modifier is not None:
            assert modifier.poll() is None, "Ctrl was no longer held at drop"
        send("button 272 0")
        if modifier is not None:
            assert modifier.wait(timeout=5) == 0
        expected = dict(before)
        dest = parent if case in ("crumb", "details-crumb") else dst
        if case not in ("invalid", "cancel", "ctrl", "current"):
            for p in ([src / (case + "-keep.dat")] if case == "unselected" else files):
                key_from = str(p.relative_to(parent))
                data = before[key_from]
                del expected[key_from]
                expected[str((dest / p.name).relative_to(parent))] = data
        # No recovery while a pointer or modifier is held. Only isolated
        # post-release outcome checks are collected; transport/setup failures
        # above abort immediately. Keep the application alive for the late pass.
        checks[case] = expected
        evidence["inventory"] = lambda: {"expected_hex": byte_map(expected),
                                         "actual_hex": byte_map(inventory(case))}
        def verify_outcome():
            if case not in ("invalid", "cancel", "ctrl", "current"):
                wait(lambda: inventory(case) == expected)
            else:
                time.sleep(.45)
                assert inventory(case) == expected, case
                assert all(at(row[0], "Accessible", "GetState")[0] & (1 << 23) for row in rows), (
                    case, "rejected or cancelled drag lost its original selection")
            if case in ("details", "grid", "crumb", "details-crumb", "cancel"):
                wait(lambda: not feedback(target[0], hints))

        def failed(err):
            print(f"FAIL Files DnD: {case}: {err!r}", flush=True)
            emit_evidence(evidence)
        if results.verify(case, verify_outcome, failed):
            print("PASS Files DnD:", case, flush=True)

    # Recheck every case, including previously failed ones, after all gestures.
    for case, expected in checks.items():
        def verify_late():
            actual = inventory(case)
            assert actual == expected, (case, "late inventory", byte_map(expected), byte_map(actual))
        results.verify(case + " late", verify_late,
                       lambda err: print("FAIL Files DnD:", repr(err), flush=True))
    results.finish()  # Never write a success report after a failed case.
    report.write_text(json.dumps({"passed": True, "actual_wayland_pointer": True,
                                 "real_file_bytes": True, "cases": list(checks)}, indent=2) + "\n")
