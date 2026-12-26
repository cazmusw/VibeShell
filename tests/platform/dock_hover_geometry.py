"""Measure the local Dock silhouette on a synthetic, private headless seat."""
import json
from pathlib import Path
import select
import subprocess
import time
import tomllib

from dock_behavior import first_bottom_icon


def run(args, env, children, logs, ctl, wait, windows):
    pins = [f"mosaic-geometry-{i}.desktop" for i in range(9)]
    ctl("config", "set", f"pins={json.dumps(pins)}\ndock.auto_hide=false\ndock.show_utilities=false\n"
        "dock.icon_size=48\ndock.hover.cards_enabled=false\ngeneral.reduced_motion=false\n"
        "dock.magnification=true\ndock.hover.zoom_percent=0\ndock.hover.background_percent=25\n"
        "dock.hover.grow_ms=0\ndock.hover.shrink_ms=0\ndock.hover.radius_percent=77\n"
        "dock.background_color='#15395d'\ndock.transparency_percent=0")
    output = tomllib.loads(ctl("outputs").stdout)["outputs"][0]
    width, height = output["width"], output["height"]
    pointer = subprocess.Popen([args.pointer, str(width), str(height)], env=env,
                               stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True)
    children.append(pointer)

    def send(command):
        pointer.stdin.write(command + "\n")
        pointer.stdin.flush()

    def move(x, y):
        send(f"move {x} {y}")
        assert select.select([pointer.stdout], [], [], 3)[0]
        assert pointer.stdout.readline().strip() == "ok"

    def state():
        return tomllib.loads(ctl("dock", "state").stdout)

    def shot():
        capture = subprocess.check_output(
            [args.grim, "-t", "ppm", "-s", "1", "-o", output["connector"], "-"],
            env=env, timeout=4)
        magic, size, maximum, data = capture.split(b"\n", 3)
        assert (magic, size, maximum) == (b"P6", f"{width} {height}".encode(), b"255")
        return data

    # Pixel-matched solid custom colour isolates the body from icon, desktop
    # and panel pixels. Both far samples are independent negative controls.
    ink = bytes.fromhex("15395d")
    x = width // 2
    far = (x - 190, x + 190)

    def ys(data, col):
        return [y for y in range(height - 155, height)
                if data[3 * (width * y + col):3 * (width * y + col) + 3] == ink]

    def tops():
        data = shot()
        return [min(ys(data, col), default=height) for col in (x, *far)]

    def bottoms():
        data = shot()
        return [max(ys(data, col), default=-1) for col in (x, *far)]

    move(15, 100)
    wait(lambda: not state()["animation_active"])
    baseline = state()
    rest = wait(lambda: t if (t := tops())[0] < height - 30 and t[0] == t[1] == t[2] else None)
    bottom_gap = height - 1 - max(ys(shot(), x))
    # The 12px native margin remains configured; enabled bottom motion has
    # exactly eight further logical pixels of idle, transparent room.
    assert 20 <= bottom_gap <= 22, (bottom_gap, rest)
    rest_bottom = bottoms()

    # Disable just icon zoom so the glyph cannot mask a broken background
    # input region. Test both painted and transparent pixels at the same y.
    _, y = first_bottom_icon(baseline, width, height, 0)
    move(x, y)
    live = wait(lambda: t if (t := tops())[0] < rest[0] - 5 and t[1:] == rest[1:] else None)
    lower = wait(lambda: y if (y := bottoms())[0] > rest_bottom[0] + 4
                 and y[1:] == rest_bottom[1:] else None)
    probe_y = (rest[0] + live[0]) // 2
    move(x, probe_y)
    time.sleep(.25)
    assert tops()[0] < rest[0] - 5, "painted hover bulge lost input to the window underneath"
    move(far[1], probe_y)
    time.sleep(.25)
    assert tops() == rest, "far transparent pixels must pass through, not move the lens"
    move(15, 100)
    wait(lambda: tops() == rest and bottoms() == rest_bottom)
    for k in ("width", "height", "layout_revision", "exclusive_zone"):
        assert state()[k] == baseline[k], k

    # With icon zoom enabled, the pointer can also enter and leave the
    # expanded visual, while reduced motion turns the magnification off.
    ctl("config", "set", "dock.hover.zoom_percent=70")
    _, icon_y = first_bottom_icon(state(), width, height, 70)
    move(x, icon_y)
    wait(lambda: state()["max_scale"] > 1.3)
    move(x, probe_y)
    time.sleep(.25)
    assert state()["max_scale"] > 1.3
    move(far[1], probe_y)
    wait(lambda: state()["max_scale"] == 1.)
    move(x, icon_y)
    wait(lambda: state()["max_scale"] > 1.3)
    ctl("config", "set", "general.reduced_motion=true")
    wait(lambda: state()["max_scale"] == 1. and tops()[0] >= rest[0])
    move(15, 100)
    legacy_gap = wait(lambda: g if 12 <= (g := height - 1 - max(ys(shot(), x), default=0)) <= 14 else None)
    send("quit")
    assert pointer.wait(timeout=3) == 0
    result = {"passed": True, "baseline_bottom_gap_to_fill_px": bottom_gap,
              "rest_top_y": rest, "hover_top_y": live,
              "rest_bottom_y": rest_bottom, "hover_bottom_y": lower,
              "reduced_motion_legacy_gap_px": legacy_gap, "painted_local_lens_accepts_pointer": True,
              "far_cross_section_unchanged": True, "far_transparent_input_passes": True,
              "positive_zoom_enter_leave": True, "static_geometry": True, "reduced_motion": True}
    Path(args.report).with_name("dock-hover-geometry.json").write_text(json.dumps(result, indent=2) + "\n")
    print(json.dumps(result), flush=True)
