#!/usr/bin/env python3
"""Real output-mode rollback checks; deliberately create and address only our own compositor."""
import argparse
import json
import os
import selectors
import shutil
import subprocess
import tempfile
import time
from pathlib import Path


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--settings", required=True, type=Path)
    parser.add_argument("--wlr-randr", default="wlr-randr")
    parser.add_argument("--labwc", default="labwc")
    args = parser.parse_args()
    settings = args.settings.resolve(strict=True)
    randr = shutil.which(args.wlr_randr)
    labwc = shutil.which(args.labwc)
    if not randr or not labwc:
        parser.error("requires a real labwc and wlr-randr (or their explicit absolute paths)")
    with tempfile.TemporaryDirectory(prefix="mosaic-settings-guard-") as directory:
        root = Path(directory)
        only_bus = f"unix:path={root}/nonexistent-private-bus"
        env = {
            "PATH": os.pathsep.join([str(Path(labwc).parent), str(Path(randr).parent), os.defpath]),
            "HOME": str(root), "LANG": "C", "XDG_RUNTIME_DIR": str(root),
            "WAYLAND_DISPLAY": "wayland-0", "WLR_BACKENDS": "headless",
            "WLR_HEADLESS_OUTPUTS": "2", "WLR_RENDERER": "pixman", "WLR_LIBINPUT_NO_DEVICES": "1",
            "DBUS_SESSION_BUS_ADDRESS": only_bus, "DBUS_SYSTEM_BUS_ADDRESS": only_bus,
        }
        for var in ["XDG_CONFIG_HOME", "XDG_CONFIG_DIRS", "XDG_DATA_HOME", "XDG_DATA_DIRS",
                    "XDG_CACHE_HOME", "XDG_STATE_HOME"]:
            env[var] = str(root / var)
            (root / var).mkdir(mode=0o700)
        conf = root / "labwc"
        conf.mkdir()
        (conf/"rc.xml").write_text("<labwc_config/>")
        (conf/"autostart").write_text("")
        (conf/"environment").write_text("")
        with (root/"compositor.log").open("wb") as log, subprocess.Popen(
            [labwc, "-C", str(conf)], env=env, stdout=log, stderr=log
        ) as compositor:
            try:
                def probe():
                    raw = subprocess.check_output([randr, "--json"], env=env, timeout=4)
                    heads = json.loads(raw)
                    assert {h["name"] for h in heads} == {"HEADLESS-1", "HEADLESS-2"}, heads
                    return next(h for h in heads if h["name"] == "HEADLESS-1")
                for _ in range(120):
                    if (root/"wayland-0").is_socket():
                        break
                    if compositor.poll() is not None:
                        raise RuntimeError((root/"compositor.log").read_text())
                    time.sleep(.025)
                assert (root/"wayland-0").is_socket()
                def change(scale, decision):
                    h = probe()
                    m = next(m for m in h["modes"] if m["current"])
                    mode = f"{m['width']}x{m['height']}"
                    if m["refresh"] > 0:
                        mode += f"@{m['refresh']:.3f}Hz"
                    base = [mode, str(h["position"]["x"]), str(h["position"]["y"]), str(h["scale"]),
                            h["transform"], {None:"na", True:"on", False:"off"}[h.get("adaptive_sync")]]
                    target = base.copy()
                    target[3] = str(scale)
                    with subprocess.Popen([str(settings), "--display-guard", h["name"], *base, *target],
                        env=env, stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE,
                        text=True) as p:
                        try:
                            with selectors.DefaultSelector() as selector:
                                selector.register(p.stdout, selectors.EVENT_READ)
                                assert selector.select(7), "Guard did not report whether changes were applied"
                            assert p.stdout.readline().strip() == "APPLIED", p.stderr.read(512)
                            assert abs(probe()["scale"]-scale) < .005
                            if decision == "EOF":
                                p.stdin.close()
                            elif decision is not None:
                                p.stdin.write(decision+"\n")
                                p.stdin.flush()
                            code = p.wait(timeout=20)
                            assert code == (0 if decision=="KEEP" else 10), (code,p.stderr.read(512))
                            expected = scale if decision=="KEEP" else h["scale"]
                            assert abs(probe()["scale"]-expected) < .005
                        finally:
                            if p.poll() is None:
                                p.kill()
                original = probe()["scale"]
                change(1.25, "REVERT")
                change(1.25, "KEEP")
                change(1.5, "EOF")
                change(1.5, None)
                change(original, "KEEP")
                print("Verified: manual revert, keep, client exit, timeout and exact restoration on private outputs.")
            finally:
                compositor.terminate()
                try:
                    compositor.wait(timeout=5)
                except subprocess.TimeoutExpired:
                    compositor.kill()


if __name__ == "__main__":
    main()
