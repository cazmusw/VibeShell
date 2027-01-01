"""Private Labwc seat: measured GTK widget allocations and synthetic PNGs for Files."""
from contextlib import ExitStack
from pathlib import Path
import os
import subprocess
import sys
import tempfile
import time

# Retain geometry-only Wayland protocol calls. Parse the entire bounded
# libwayland line, not arbitrary matching substrings. Unknown protocol object
# names, paths, input strings and arbitrary prefixes never enter the artifact.
from collections import deque
import re
import json

INTERFACES = (
    "xdg_positioner", "xdg_popup", "xdg_surface", "xdg_wm_base",
    "wl_compositor", "wl_surface", "wp_fractional_scale_v1",
    "wp_fractional_scale_manager_v1", "wp_viewport", "wp_viewporter",
    "wl_pointer", "wl_keyboard",
)
OBJECT_INTERFACES = INTERFACES + (
    "wl_buffer", "wl_seat", "wl_output", "wl_region", "xdg_toplevel",
)
METHODS = (
    "set_anchor_rect", "set_anchor", "set_gravity", "set_constraint_adjustment",
    "set_offset", "set_size", "configure", "reposition", "repositioned",
    "set_window_geometry", "get_popup", "get_xdg_surface", "create_surface",
    "get_fractional_scale", "get_viewport", "set_buffer_scale", "set_destination",
    "set_source", "preferred_scale", "attach", "offset", "enter", "leave",
    "button", "motion", "modifiers", "destroy", "commit",
)
OBJECT_ID = r"(?:" + "|".join(OBJECT_INTERFACES) + r")[@#][0-9]{1,10}"
ARGUMENT = re.compile(
    r"(?:-?[0-9]{1,12}(?:\.[0-9]{1,8})?|(?:new id )?"
    + OBJECT_ID + r"|nil|null|\(nil\)|\(null\))"
)
PROTOCOL = re.compile(
    r"\[ *([0-9]{1,16}\.[0-9]{1,6})\] *"
    r"(?:\{[A-Za-z0-9 _.\-]{1,48}\} *)?(?:-> *)?"
    r"((?:" + "|".join(INTERFACES) + r")[@#][0-9]{1,10})"
    r"\.(" + "|".join(METHODS) + r")\((.*)\) *"
)


PHASES=("WIDE_BASELINE","WIDE_TOOLTIP","NARROW_BASELINE","NARROW_TOOLTIP",
        "OVERLAP_BASELINE","OVERLAP_POPUP")
MARKERS={f"MOSAIC_SIDEBAR_PHASE {phase}_{end}":(phase,end)
         for phase in PHASES for end in ("BEGIN","END")}


def geometry_event(line):
    if len(line)>512:
        return None
    match=PROTOCOL.fullmatch(line)
    if not match:
        return None
    timing,obj,method,raw_args=match.groups()
    args=[arg.strip() for arg in raw_args.split(",")] if raw_args.strip() else []
    if not all(ARGUMENT.fullmatch(arg) for arg in args):
        return None
    return timing,obj,method,args


def geometry_protocol(stderr):
    lines=deque(maxlen=4000)
    for line in stderr.splitlines():
        if line in MARKERS:
            lines.append(line)
        elif event:=geometry_event(line):
            timing,obj,method,args=event
            # Construct only from validated tokens, never copy the raw line/prefix.
            lines.append(f"{timing} {obj}.{method}({', '.join(args)})")
    return "\n".join(lines)+"\n"


def phase_popup_report(stderr):
    """Observe actual xdg-popup lifetimes in the same native log as phase markers."""
    live={}
    surfaces={}
    native_surfaces={}
    popup_native={}
    pending_buffers={}
    committed={}
    report={}
    active=None
    for line in stderr.splitlines():
        if line in MARKERS:
            phase,end=MARKERS[line]
            if end=="BEGIN":
                assert active is None and phase not in report, "overlapping phase markers"
                active=phase
                report[phase]={"live_start":dict(live),"created":[]}
            else:
                assert active==phase, "unbalanced phase markers"
                report[phase]["live_end"]=dict(live)
                report[phase]["mapped_end"]=[popup for popup in live
                    if committed.get(popup_native.get(popup),False)]
                active=None
            continue
        event=geometry_event(line)
        if not event:
            continue
        _,obj,method,args=event
        if obj.startswith("xdg_wm_base") and method=="get_xdg_surface":
            if len(args)==2 and args[0].startswith("new id xdg_surface") and args[1].startswith("wl_surface"):
                native_surfaces[args[0].removeprefix("new id ")]=args[1]
        elif obj.startswith("wl_surface") and method=="attach":
            if len(args)==3:
                pending_buffers[obj]=args[0].startswith("wl_buffer")
        elif obj.startswith("wl_surface") and method=="commit":
            if obj in pending_buffers:
                committed[obj]=pending_buffers.pop(obj)
        elif obj.startswith("wl_surface") and method=="destroy":
            pending_buffers.pop(obj,None)
            committed.pop(obj,None)
        elif obj.startswith("xdg_surface") and method=="set_window_geometry":
            if len(args)==4 and all(re.fullmatch(r"-?[0-9]+",v) for v in args):
                surfaces[obj]=[int(v) for v in args]
        elif obj.startswith("xdg_surface") and method=="get_popup":
            if len(args)==3 and args[0].startswith("new id xdg_popup") and args[1].startswith("xdg_surface"):
                popup=args[0].removeprefix("new id ")
                live[popup]=None
                popup_native[popup]=native_surfaces.get(obj)
                # A reused wl_surface may still have the prior lifetime's
                # committed state. Require a fresh attach and commit AFTER
                # creating this popup, not a stale buffer from a destroyed role.
                pending_buffers.pop(popup_native[popup],None)
                committed.pop(popup_native[popup],None)
                # A popup configure uses coordinates relative to parent window
                # geometry, NOT relative to the outer decorated surface.
                surfaces[popup]=surfaces.get(args[1])
                if active is not None:
                    report[active]["created"].append(popup)
        elif obj.startswith("xdg_popup") and method=="configure" and obj in live:
            if len(args)==4 and all(re.fullmatch(r"-?[0-9]+",v) for v in args):
                x,y,w,h=[int(v) for v in args]
                parent=surfaces.get(obj)
                if parent is not None:
                    live[obj]=[parent[0]+x,parent[1]+y,w,h]
        elif obj.startswith("xdg_popup") and method=="destroy":
            live.pop(obj,None)
            surfaces.pop(obj,None)
            popup_native.pop(obj,None)
    return report


def require_popup_proof(report,row):
    for phase in ("WIDE_BASELINE","NARROW_BASELINE","OVERLAP_BASELINE"):
        assert phase in report and report[phase].get("live_end")=={}, f"native popup remained in {phase}"
    wide=report["WIDE_TOOLTIP"]
    assert wide["live_start"]=={} and wide["created"]==[] and wide["live_end"]=={}, "fitting label opened a native popup"
    narrow=report["NARROW_TOOLTIP"]
    negative=report["OVERLAP_POPUP"]
    for phase in (narrow,negative):
        assert phase["live_start"]=={}, "popup present before enabling tooltip/control"
        assert len(phase["live_end"])==1, "expected exactly one native popup still mapped at capture"
        popup,box=next(iter(phase["live_end"].items()))
        assert popup in phase["created"] and box is not None and box[2]>1 and box[3]>1, "native popup was not actually configured"
        assert phase.get("mapped_end")==[popup], "native popup had no committed visible buffer at capture"
    x,y,w,h=next(iter(narrow["live_end"].values()))
    x0,y0,x1,y1=row
    assert x+w<=x0 or x>=x1 or y+h<=y0 or y>=y1, f"native popup geometry intersects target row: {(x,y,w,h)}, row={row}"


def measured_logical_row(stdout):
    match=re.search(r"GTK sidebar diagnostic phase=tooltip scale=[0-9.]+ bounds=Rect \{ x: (-?[0-9.]+), y: (-?[0-9.]+), width: ([0-9.]+), height: ([0-9.]+) \} transform=\((-?[0-9.]+),(-?[0-9.]+)\)",stdout)
    assert match, "missing measured native row geometry"
    x,y,w,h,dx,dy=map(float,match.groups())
    return x-dx,y-dy,x+w-dx,y+h-dy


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
        popup_report=phase_popup_report(p.stderr)
        (sub/"popup-phases.json").write_text(json.dumps(popup_report,indent=2,sort_keys=True)+"\n")
        # Keep test warnings/panic separately even when no test report exists.
        # Retain bounded, relevant toolkit/Rust diagnostics, not any other
        # protocol/client text that fails numeric geometry parsing.
        problems = [
            line[:512] for line in p.stderr.splitlines()
            if not line.lstrip().startswith("[")
            and any(marker in line for marker in (
                "Gtk-WARNING", "Gtk-CRITICAL", "Gdk-WARNING", "Gdk-CRITICAL",
                "GLib-GObject-CRITICAL", "panicked at", "tooltip covers or changes",
                "assertion `left", "assertion failed", "left:", "right:",
                "no native tooltip frame change detected", "lower-edge tooltip intercepted click",
            ))
        ][-100:]
        (sub/"diagnostics.txt").write_text(p.stdout[-8000:]+"\n"+"\n".join(problems)[-6000:])
        if (p.returncode or "1 passed; 0 failed" not in p.stdout
            or any(line in p.stderr for line in
                   ("Gtk-CRITICAL", "Gdk-CRITICAL", "GLib-GObject-CRITICAL"))):
            raise RuntimeError(p.stdout[-5500:] + "\n".join(problems)[-1500:])
        if expected==22:
            require_popup_proof(popup_report,measured_logical_row(p.stdout))
        frames=["wide.png", "narrow.png", "edge-hover-short.png", "edge-hover-tooltip.png",
                "edge-wide-hover-short.png", "edge-wide-hover.png", "edge-hover-stable.png"]
        if expected==22:
            frames.extend(("edge-hover-diff-mask.png","edge-overlap-before.png","edge-overlap-popup.png"))
        for frame in frames:
            data=(sub/frame).read_bytes()
            assert data.startswith(b"\x89PNG\r\n\x1a\n") and len(data)>2000

if __name__ == "__main__":
    main()
