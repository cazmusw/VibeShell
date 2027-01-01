"""Private Labwc seat: measured GTK widget allocations and synthetic PNGs for Files."""
from contextlib import ExitStack
from pathlib import Path
import os
import subprocess
import sys
import tempfile
import time

# Retain geometry-only Wayland protocol calls. The raw client trace may include
# unrelated MIME/application data, and never leaves the disposable process.
import re

PROTOCOL = re.compile(r"(xdg_positioner|xdg_popup|xdg_surface|xdg_wm_base|wl_compositor|wl_surface|wp_fractional_scale_v1|wp_fractional_scale_manager_v1|wp_viewport|wp_viewporter|wl_pointer|wl_keyboard)[@#]\d+\.(set_anchor_rect|set_anchor|set_gravity|set_constraint_adjustment|set_offset|set_size|configure|reposition|repositioned|set_window_geometry|get_popup|get_xdg_surface|create_surface|get_fractional_scale|get_viewport|set_buffer_scale|set_destination|set_source|preferred_scale|attach|offset|enter|leave|button|motion|modifiers|destroy)\(([^)]*)\)")

def geometry_protocol(stderr):
    lines=[]
    for line in stderr.splitlines():
        m=PROTOCOL.search(line)
        if m:
            # Protocol object identities, timestamps and numeric geometry only;
            # no input text, paths, or unknown arguments.
            raw=m.group(0)
            if re.fullmatch(r"[a-zA-Z0-9_@#.,()+\- /]*",raw):
                timing=line.partition("]")[0].strip("[ ") if line.startswith("[") else ""
                lines.append((timing+" "+raw).strip())
    return "\n".join(lines[-4000:])+"\n"

def main():
    variants = [("after", Path(sys.argv[1]), 22)]
    if len(sys.argv) == 4:
        variants.insert(0, ("before", Path(sys.argv[3]), 16))
    out = Path(sys.argv[2])
    out.mkdir()
    failures=[]
    for scale in (1,1.25,1.5,2):
        for name,binary,expected in variants:
            sub=out/f"{name}-{scale}"
            sub.mkdir()
            try:
                run_case(sub,name,binary,expected,scale)
            except Exception as exc:
                failures.append(f"{name}-{scale}")
                # Case fixtures have distinct compositor/bus state. A failed
                # pointer interaction never contaminates another scale.
                print(f"FAIL sidebar {name} scale {scale}: {str(exc)[-7000:]}",flush=True)
            else:
                print(f"PASS sidebar {name} scale {scale}: directly measured GTK, wide/narrow PNG",flush=True)
    if failures:
        raise RuntimeError("failed sidebar variants: "+", ".join(failures))

def run_case(sub,name,binary,expected,scale):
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
        mode = f"{int(1280 * scale)}x{int(800 * scale)}@60Hz"
        subprocess.run(["wlr-randr", "--output", "HEADLESS-1", "--custom-mode", mode,
                        "--scale", str(scale)], env=env, check=True, timeout=10)
        output=subprocess.run(["wlr-randr"],env=env,check=True,timeout=10,capture_output=True,text=True)
        (sub/"output-mode.txt").write_text(output.stdout)
        p = subprocess.run([binary, "--ignored", "--exact",
                            "browser::places::sidebar_fixture::files_sidebar_native_geometry",
                            "--nocapture", "--test-threads=1"],
                           env=dict(env, WAYLAND_DEBUG="client",
                                    MOSAIC_SIDEBAR_OUTPUT=str(sub),
                                    MOSAIC_SIDEBAR_EXPECTED_ICON=str(expected),
                                    MOSAIC_SIDEBAR_SCALE=str(scale)),
                           capture_output=True, text=True, timeout=45)
        (sub/"geometry.txt").write_text("\n".join(l for l in p.stdout.splitlines()
                                                      if "GTK sidebar " in l)+"\n")
        (sub/"wayland-geometry.txt").write_text(geometry_protocol(p.stderr))
        # Keep test warnings/panic separately even when no test report exists.
        problems=[l for l in p.stderr.splitlines() if not l.lstrip().startswith("[")]
        (sub/"diagnostics.txt").write_text(p.stdout[-8000:]+"\n"+"\n".join(problems)[-6000:])
        if (p.returncode or "1 passed; 0 failed" not in p.stdout
            or any(line in p.stderr for line in
                   ("Gtk-CRITICAL", "Gdk-CRITICAL", "GLib-GObject-CRITICAL"))):
            raise RuntimeError(p.stdout[-5500:] + "\n".join(problems)[-1500:])
        frames=["wide.png", "narrow.png", "edge-hover-short.png", "edge-hover-tooltip.png",
                "edge-wide-hover-short.png", "edge-wide-hover.png", "edge-hover-stable.png"]
        if expected==22:
            frames.append("edge-hover-diff-mask.png")
        for frame in frames:
            data=(sub/frame).read_bytes()
            assert data.startswith(b"\x89PNG\r\n\x1a\n") and len(data)>2000

if __name__ == "__main__":
    main()
