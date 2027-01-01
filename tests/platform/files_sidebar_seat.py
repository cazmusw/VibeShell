"""Private Labwc seat: measured GTK widget allocations and synthetic PNGs for Files."""
from contextlib import ExitStack
from pathlib import Path
import os
import subprocess
import sys
import tempfile
import time

def main():
    variants = [("after", Path(sys.argv[1]), 22)]
    if len(sys.argv) == 4:
        variants.insert(0, ("before", Path(sys.argv[3]), 16))
    out = Path(sys.argv[2])
    out.mkdir()
    with tempfile.TemporaryDirectory(prefix="mosaic-fs-side-") as tmp, ExitStack() as stack:
        root = Path(tmp)
        for folder in ("home", "run", "config", "cache", "data", "state", "labwc"):
            (root / folder).mkdir(mode=0o700)
        (root / "home/.sidebar-synthetic").touch()
        for folder in ("Pictures", "Downloads"):
            (root / "home" / folder).mkdir()
        (root / "home/Pictures/Synthetic folder").mkdir()
        (root / "home/Pictures/diagram.txt").write_text("Mosaic sidebar fixture\n")
        for file in ("autostart", "environment"):
            (root / "labwc" / file).touch()
        (root / "labwc/rc.xml").write_text("<labwc_config/>")
        addr = "unix:path=" + str(root / "run/bus")
        conf = root / "bus.conf"
        conf.write_text("<busconfig><type>session</type><listen>" + addr +
                        '</listen><auth>EXTERNAL</auth><policy context="default">'
                        '<allow own="*"/><allow send_destination="*"/><allow receive_sender="*"/>'
                        "</policy></busconfig>")
        env = dict(os.environ, DBUS_SESSION_BUS_ADDRESS=addr, DBUS_SYSTEM_BUS_ADDRESS=addr,
                   HOME=str(root / "home"), XDG_RUNTIME_DIR=str(root / "run"),
                   XDG_CONFIG_HOME=str(root / "config"), XDG_CACHE_HOME=str(root / "cache"),
                   XDG_DATA_HOME=str(root / "data"), XDG_STATE_HOME=str(root / "state"),
                   GDK_BACKEND="wayland", WAYLAND_DISPLAY="wayland-0", GSK_RENDERER="cairo",
                   WLR_BACKENDS="headless", WLR_HEADLESS_OUTPUTS="1", WLR_RENDERER="pixman",
                   WLR_LIBINPUT_NO_DEVICES="1", GTK_A11Y="none", GSETTINGS_BACKEND="memory",
                   MOSAIC_LANGUAGE="ru", LANG="C.UTF-8")
        env.pop("GDK_SCALE", None)

        def start(command, socket):
            p = subprocess.Popen(command, env=env)
            def stop():
                if p.poll() is None:
                    p.terminate()
                    try:
                        p.wait(timeout=5)
                    except subprocess.TimeoutExpired:
                        p.kill()
                        p.wait()
            stack.callback(stop)
            until = time.monotonic() + 10
            while not socket.is_socket():
                if p.poll() is not None or time.monotonic() >= until:
                    raise RuntimeError(f"{command[0]} failed to start")
                time.sleep(.05)
        start(["dbus-daemon", "--nofork", "--config-file=" + str(conf)], root / "run/bus")
        start(["labwc", "--config-dir", str(root / "labwc")], root / "run/wayland-0")
        for scale in (1, 1.25, 1.5, 2):
            mode = f"{int(1280 * scale)}x{int(800 * scale)}@60Hz"
            subprocess.run(["wlr-randr", "--output", "HEADLESS-1", "--custom-mode", mode,
                            "--scale", str(scale)], env=env, check=True, timeout=10)
            for name, binary, expected in variants:
                sub = out / f"{name}-{scale}"
                sub.mkdir()
                profile = root / f"profile-{name}-{scale}"
                profile.mkdir(mode=0o700)
                for component in ("config","cache","data","state"):
                    (profile / component).mkdir(mode=0o700)
                p = subprocess.run([binary, "--ignored", "--exact",
                                    "browser::places::sidebar_fixture::files_sidebar_native_geometry",
                                    "--nocapture", "--test-threads=1"],
                                   env=dict(env, XDG_CONFIG_HOME=str(profile/"config"),
                                            XDG_CACHE_HOME=str(profile/"cache"), XDG_DATA_HOME=str(profile/"data"),
                                            XDG_STATE_HOME=str(profile/"state"),
                                            MOSAIC_SIDEBAR_OUTPUT=str(sub),
                                            MOSAIC_SIDEBAR_EXPECTED_ICON=str(expected),
                                            MOSAIC_SIDEBAR_SCALE=str(scale)),
                                   capture_output=True, text=True, timeout=45)
                if (p.returncode or "1 passed; 0 failed" not in p.stdout
                    or any(line in p.stderr for line in
                           ("Gtk-CRITICAL", "Gdk-CRITICAL", "GLib-GObject-CRITICAL"))):
                    raise RuntimeError(p.stdout[-3500:] + p.stderr[-3500:])
                (sub / "geometry.txt").write_text("\n".join(l for l in p.stdout.splitlines()
                                                             if "GTK sidebar " in l) + "\n")
                for frame in ("wide.png", "narrow.png", "edge-hover-short.png", "edge-hover-tooltip.png",
                              "edge-wide-hover-short.png", "edge-wide-hover.png"):
                    data = (sub / frame).read_bytes()
                    assert data.startswith(b"\x89PNG\r\n\x1a\n") and len(data)>2000
                print(f"PASS sidebar {name} scale {scale}: directly measured GTK, wide/narrow PNG", flush=True)

if __name__ == "__main__":
    main()
