"""Run the opt-in GTK library test on a new headless compositor, never the active desktop."""
import argparse
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import time

CASE = "wallpaper::engine_ui::gui_test::actual_editor_selector_discovers_filters_and_selects"


def smoke(binary, screenshot=None, case=CASE, rollover=False):
    if os.geteuid() == 0:
        raise ValueError("Run as a regular user, not root")
    tools = {name: shutil.which(name) for name in ("dbus-daemon", "labwc", "grim")}
    for name in ("dbus-daemon", "labwc", *(("grim",) if screenshot else ())):
        if not tools[name]:
            raise FileNotFoundError(name)
    with tempfile.TemporaryDirectory(dir="/tmp", prefix="mosaic-wallpaper-smoke-") as work:
        root = Path(work)
        for folder in ("home", "config", "data", "cache", "runtime", "empty", "state", "labwc"):
            (root / folder).mkdir(mode=0o700)
        (root / "labwc/rc.xml").write_text("<labwc_config/>")
        (root / "labwc/autostart").write_text("")
        (root / "labwc/environment").write_text("")
        address = f"unix:path={root}/runtime/bus"
        (root / "private.conf").write_text(
            "<busconfig><type>session</type><auth>EXTERNAL</auth>" +
            f"<listen>{address}</listen>" +
            '<policy context="default"><allow send_destination="*"/><allow receive_sender="*"/>'
            '<allow own="*"/></policy></busconfig>'
        )
        env = {
            "PATH": os.defpath, "LANG": "C.UTF-8", "HOME": str(root / "home"),
            "XDG_DATA_HOME": str(root / "data"), "XDG_CONFIG_HOME": str(root / "config"),
            "XDG_DATA_DIRS": str(root / "empty"), "XDG_CONFIG_DIRS": str(root / "empty"),
            "XDG_RUNTIME_DIR": str(root / "runtime"), "XDG_STATE_HOME": str(root / "state"),
            "XDG_CACHE_HOME": str(root / "cache"), "DBUS_SESSION_BUS_ADDRESS": address,
            "DBUS_SYSTEM_BUS_ADDRESS": address, "WAYLAND_DISPLAY": "wayland-0",
            "WLR_BACKENDS": "headless", "WLR_HEADLESS_OUTPUTS": "1", "WLR_RENDERER": "pixman",
            "WLR_LIBINPUT_NO_DEVICES": "1", "GDK_BACKEND": "wayland", "GSK_RENDERER": "cairo",
            "GTK_A11Y": "none", "GTK_USE_PORTAL": "0", "GSETTINGS_BACKEND": "memory",
            "MOSAIC_TEST_LIBRARY_ROOT": work,
        }
        if rollover:
            env["MOSAIC_TEST_DAILY_ROLLOVER"] = "1"
        if screenshot:
            env["MOSAIC_TEST_CAPTURE"] = "1"
        procs = []
        logs = []

        def start(args, name):
            log = (root / (name + ".log")).open("wb")
            logs.append(log)
            p = subprocess.Popen(args, env=env, stdout=log, stderr=log)
            procs.append(p)
            return p

        def wait(predicate):
            end = time.monotonic() + 8
            while not predicate():
                if time.monotonic() > end or any(p.poll() is not None for p in procs):
                    raise RuntimeError("Private GUI did not become ready")
                time.sleep(0.04)

        try:
            start([tools["dbus-daemon"], "--nofork", f"--config-file={root}/private.conf"], "bus")
            wait((root / "runtime/bus").is_socket)
            start([tools["labwc"], "-C", str(root / "labwc")], "labwc")
            wait((root / "runtime/wayland-0").is_socket)
            test = start([binary, case, "--ignored", "--exact", "--nocapture", "--test-threads=1"], "test")
            if screenshot:
                wait((root / "gui-ready").is_file)
                subprocess.run([tools["grim"], "-o", "HEADLESS-1", str(screenshot)], check=True,
                               timeout=4, env=env)
                (root / "captured").touch()
            if test.wait(95 if rollover else 12) != 0:
                raise RuntimeError("Wallpaper library GTK smoke failed")
        finally:
            for p in reversed(procs):
                if p.poll() is None:
                    p.terminate()
            for p in procs:
                try:
                    p.wait(timeout=3)
                except subprocess.TimeoutExpired:
                    p.kill()
                    p.wait()
            for log in logs:
                log.close()
            if (root / "test.log").exists():
                print((root / "test.log").read_text())


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    parser.add_argument("--screenshot", type=Path)
    parser.add_argument("--daily-schedule", action="store_true", help="Run the real local daily/manual schedule GTK smoke")
    parser.add_argument("--daily-rollover", action="store_true", help="Additionally wait for an actual next-minute transition; do not change the clock")
    args = parser.parse_args()
    if args.daily_rollover: args.daily_schedule = True
    if args.daily_schedule and args.screenshot: parser.error("The schedule smoke checks actual decoded layer colors and does not request a screenshot")
    case = "wallpaper::ui::schedule::smoke::native_editor_and_layer_follow_local_period_then_manual" if args.daily_schedule else CASE
    smoke(args.binary.resolve(strict=True), args.screenshot, case, args.daily_rollover)
