"""Measure native per-window frames and hover timing on a disposable headless seat."""
import argparse
from contextlib import ExitStack
import json
import os
from pathlib import Path
import re
import select
import subprocess as sp
import tempfile
import time
import tomllib
from urllib.parse import quote

from dock_behavior import first_bottom_icon
from session_isolation import fixture_environment

COLORS = {"red": bytes.fromhex("fb194f"), "blue": bytes.fromhex("14aaf6")}
GLOBALS = {"ext_foreign_toplevel_list_v1", "ext_image_copy_capture_manager_v1",
           "ext_foreign_toplevel_image_capture_source_manager_v1"}


def wait_for(check, reason, seconds=4):
    end = time.monotonic() + seconds
    while time.monotonic() < end:
        if result := check():
            return result
        time.sleep(.005)
    raise RuntimeError(reason)


def stop(process):
    if process.poll() is None:
        process.terminate()
        try:
            process.wait(3)
        except sp.TimeoutExpired:
            process.kill()
            process.wait(3)


def measure(args, root, children):
    for name in ("runtime", "home", "empty", "config/mosaic-shell", "labwc", "share/applications"):
        (root / name).mkdir(mode=0o700, parents=True)
    (root / "labwc/rc.xml").write_text("<labwc_config/>\n")
    for name in ("autostart", "environment"):
        (root / "labwc" / name).touch()
    (root / "config/mosaic-shell/config.toml").write_text("schema_version=1\nrevision=0\npins=[]\n")
    (root / "share/applications/mosaic-stage-0-probe.desktop").write_text(
        "[Desktop Entry]\nType=Application\nName=Preview test fixture\nExec=false\n"
        "Icon=application-x-executable\n")

    address = "unix:path=" + quote(str(root / "bus"), safe="/")
    (root / "bus.conf").write_text(
        '<busconfig><type>session</type><listen>' + address + '</listen><auth>EXTERNAL</auth>'
        '<policy context="default"><allow own="*"/><allow send_destination="*"/>'
        '<allow receive_sender="*"/></policy></busconfig>')
    # Never attach to the login compositor or D-Bus/audio session.
    env = fixture_environment({**os.environ, "DBUS_SESSION_BUS_ADDRESS": address}, root, root, outputs=1)

    def launch(argv, stdout=sp.DEVNULL, **kwargs):
        p = sp.Popen(argv, env=env, stdout=stdout, stderr=sp.DEVNULL, **kwargs)
        children.callback(stop, p)
        return p

    def output(argv):
        return sp.check_output(argv, env=env, stderr=sp.PIPE, timeout=3)

    def ctl(*cmd):
        return output([args.bin_dir / "shellctl", *cmd]).decode()

    def windows():
        return [r for line in ctl("windows").splitlines() if
                len(r := line.split("\t")) >= 5 and r[2] == '"mosaic-stage-0-probe"']

    launch(["dbus-daemon", "--nofork", "--nopidfile", "--config-file=" + str(root / "bus.conf")])
    wait_for((root / "bus").is_socket, "private D-Bus not ready")
    compositor = launch([args.labwc, "--config-dir", root / "labwc"])
    wait_for(lambda: compositor.poll() is None and (root / "runtime/wayland-0").is_socket(),
             "private headless labwc not ready")
    launch([args.bin_dir / "mosaic-services"])
    launch([args.bin_dir / "mosaic-shell"])

    def shell_ready():
        try:
            return bool(ctl("dock", "state"))
        except (sp.CalledProcessError, sp.TimeoutExpired):
            return False

    wait_for(shell_ready, "Mosaic shell not ready on fixture bus", 8)
    if args.same_title:
        env["MOSAIC_TEST_SAME_TITLE"] = "1"
    else:
        # Keep the independent grim benchmark isolated from shell prefetch requests.
        ctl("config", "set", "dock.hover.cards_enabled=false")
    for count, color in enumerate(COLORS, 1):
        launch([args.probe, "--preview-" + color])
        wait_for(lambda: len(windows()) == count, "probe registration timed out")
    wait_for(lambda: len(windows()) == 2, "two synthetic windows were not registered")

    # Grim enumerates handles to find its target. Record only the test windows and
    # never log the trace or the opaque identifiers. Missing target is intentional.
    trace = sp.run([args.grim, "-T", "mosaic-test-not-present", "-"], timeout=3, text=True,
                   stdout=sp.DEVNULL, stderr=sp.PIPE, env={**env, "WAYLAND_DEBUG": "client"})
    globals_seen, handles = set(), {}
    for line in trace.stderr.splitlines():
        if "wl_registry" in line and ".global(" in line:
            globals_seen.update(name for name in GLOBALS if '"' + name + '"' in line)
        event = re.search(r'ext_foreign_toplevel_handle_v1[#@](\d+)\.(title|identifier)\("([^"]+)"\)', line)
        if event:
            obj, key, value = event.groups()
            handles.setdefault(obj, {})[key] = value
    if missing := GLOBALS - globals_seen:
        raise RuntimeError("Per-window capture not advertised: " + ", ".join(sorted(missing)))
    ids = {c: h["identifier"] for c in COLORS for h in handles.values()
           if h.get("title") == c.title() + " preview fixture" and h.get("identifier")}
    if args.same_title:
        assert len({h.get("identifier") for h in handles.values()
                    if h.get("title") == "Identical preview fixture" and h.get("identifier")}) == 2
        # Do not infer identity from enumeration order or pre-capture the windows.
        ids = {}
    elif ids.keys() != COLORS.keys() or len(set(ids.values())) != 2:
        raise RuntimeError("Distinct fixture capture identifiers were not available")

    def elapsed(start):
        return round((time.monotonic() - start) * 1000, 3)

    def source_frames():
        result = {}
        for color, identifier in ids.items():
            samples = []
            for _ in range(4):
                t = time.monotonic()
                png = output([args.grim, "-s", "0.25", "-T", identifier, "-t", "png", "-l", "1", "-"])
                samples.append(elapsed(t))
                assert png.startswith(b"\x89PNG\r\n\x1a\n") and len(png) > 100
            ppm = output([args.grim, "-s", "0.25", "-T", identifier, "-t", "ppm", "-"])
            magic, dimensions, maxval, pixels = ppm.split(b"\n", 3)
            assert magic == b"P6" and maxval == b"255" and pixels.count(COLORS[color]) > 3000
            result[color] = {"png_ms": samples, "dimensions": dimensions.decode(),
                             "exact_color_pixels": pixels.count(COLORS[color])}
        return result

    result = {"capture_protocols": sorted(globals_seen), "visible": source_frames()}
    for row in windows():
        ctl("window", "minimize", *row[:2])
    wait_for(lambda: len(rows := windows()) == 2 and all(r[4] == "true" for r in rows),
             "compositor did not confirm both minimizes")
    result["minimized"] = source_frames()
    ctl("config", "set", "dock.magnification=false\ndock.hover.cards_enabled=true")
    pointer = launch([args.pointer, "1280", "720"], stdin=sp.PIPE, stdout=sp.PIPE,
                     text=True, bufsize=1)

    def move(x, y):
        pointer.stdin.write(f"move {x} {y}\n")
        pointer.stdin.flush()
        assert select.select([pointer.stdout], [], [], 2)[0] and pointer.stdout.readline().strip() == "ok"

    def seen():
        ppm = output([args.grim, "-t", "ppm", "-o", "HEADLESS-1", "-"])
        magic, size, maximum, pixels = ppm.split(b"\n", 3)
        assert (magic, size, maximum) == (b"P6", b"1280 720", b"255")
        found = [c for c, rgb in COLORS.items() if pixels.count(rgb) > 3000]
        if len(found) == 2:
            # Windows were registered in red, blue order. Check the actual card positions.
            def left_edge(rgb):
                return (pixels.index(rgb * 16) // 3) % 1280
            assert left_edge(COLORS["red"]) < left_edge(COLORS["blue"]), "swapped thumbnails"
        return found

    def trial(delay):
        move(12, 400)
        wait_for(lambda: not ctl("dock", "cards").split(), "previous preview did not close")
        assert not seen(), "minimized source colors already on screen before hover"
        ctl("config", "set", f"dock.hover.cards_show_delay_ms={delay}")
        state = tomllib.loads(ctl("dock", "state"))
        x, y = first_bottom_icon(state, 1280, 720, 90)
        t = time.monotonic()
        move(x, y)
        wait_for(lambda: len(ctl("dock", "cards").split()) == 2, "no two-window group on hover")
        ready = elapsed(t)
        wait_for(lambda: len(seen()) == 2, "both window images did not appear")
        painted = elapsed(t)
        # Negative control tests the configured timer, not a hardware rendering SLA.
        if delay and ready < delay - 40:
            raise AssertionError(f"early display: requested {delay} ms, observed {ready} ms")
        return {"configured_ms": delay, "cards_observed_by_ms": ready, "both_frames_by_ms": painted}

    if args.same_title:
        time.sleep(9)  # Exceed the previous eight-second cache lifetime before first hover.
    first, delayed, repeat = trial(0), trial(700), trial(0)
    # Compare against a deliberate delay in the same session rather than
    # promising zero compositor latency or a particular refresh rate.
    if max(first["cards_observed_by_ms"], repeat["cards_observed_by_ms"]) + 350 >= delayed["cards_observed_by_ms"]:
        raise AssertionError(("0 ms path not distinguishable from the 700 ms control", first, delayed, repeat))
    result["hover"] = [first, delayed, repeat]
    return result


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--labwc", default="labwc")
    parser.add_argument("--grim", default="grim")
    parser.add_argument("--bin-dir", required=True, type=Path, help="directory containing Mosaic executables")
    parser.add_argument("--same-title", action="store_true", help="exercise identical app IDs and titles")
    parser.add_argument("--probe", required=True, help="project's layer-smoke fixture")
    parser.add_argument("--pointer", required=True, help="project's mosaic-pointer-fixture")
    with tempfile.TemporaryDirectory(prefix="mosaic-labwc-preview-") as tmp, ExitStack() as children:
        print(json.dumps(measure(parser.parse_args(), Path(tmp), children), indent=2))
