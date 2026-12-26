"""Exercise the optional edge protocol on a private native labwc display."""
import argparse
from contextlib import ExitStack
import json
import os
from pathlib import Path
import select
import subprocess as sp
import sys
import tempfile
import time

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from session_isolation import fixture_environment


def wait(check, why, timeout=4):
    until = time.monotonic() + timeout
    while time.monotonic() < until:
        if result := check():
            return result
        time.sleep(.01)
    raise RuntimeError(why)


def stop(p):
    if p.poll() is None:
        p.terminate()
        try:
            p.wait(2)
        except sp.TimeoutExpired:
            p.kill()
            p.wait(2)


def run(args, root, stack):
    for d in ("runtime", "home", "empty", "config", "cache", "share", "state", "labwc"):
        (root / d).mkdir(mode=0o700)
    for f in ("autostart", "environment"):
        (root / "labwc" / f).touch()
    (root / "labwc/rc.xml").write_text("<labwc_config/>\n")
    env = fixture_environment({**os.environ, "DBUS_SESSION_BUS_ADDRESS": f"unix:path={root}/bus"},
                              root, root, outputs=1)
    def launch(name, argv, sync=False):
        log = stack.enter_context((root / (name + ".log")).open("w"))
        err = stack.enter_context((root / (name + ".err")).open("w"))
        p = sp.Popen(argv, env=env, stdin=sp.PIPE, stdout=sp.PIPE if sync else log, stderr=err,
                     text=True)
        stack.callback(stop, p)
        return p

    comp = launch("comp", [args.labwc, "--config-dir", root / "labwc"])
    wait(lambda: comp.poll() is None and (root / "runtime/wayland-0").is_socket(), "compositor")
    desktop = launch("desktop", [args.probe, "desktop"])
    dock = launch("dock", [args.probe, "dock-reserve" if args.lower_reserve else "dock"])
    pointer = launch("pointer", [args.pointer, "1280", "720"], sync=True)
    def lines(name):
        return (root / (name + ".log")).read_text().splitlines()
    def has(name, line):
        return line in lines(name)
    wait(lambda: has("dock", "READY") and has("desktop", "READY"), "native windows")
    if args.stock:
        assert has("dock", "UNSUPPORTED")
    else:
        assert has("dock", "SUPPORTED")
    def send(cmd):
        pointer.stdin.write(cmd + "\n"); pointer.stdin.flush()
        assert select.select([pointer.stdout], [], [], 3)[0]
        assert pointer.stdout.readline().strip() == "ok"
    def arm(g):
        send("move 320 400")
        time.sleep(.04)
        send("move 640 680")
        wait(lambda: has("dock", f"ARM {g}"), f"arm {g}")
    if not args.stock:
        arm(1)
        if args.lower_reserve:
            send("move 640 695")
            assert not has("dock", "HELD 1")
            send("move 640 704")
            wait(lambda: has("dock", "HELD 1"), "held in native transparent lower reserve")
            send("button 272 1"); send("button 272 0")
            wait(lambda: has("desktop", "DESKTOP_CLICK"), "underlying reserve click")
            assert "DOCK_CLICK" not in lines("dock")
        send("move 640 719")
        wait(lambda: has("dock", "HELD 1"), "held to physical bottom")
        for x, y in ((645, 718), (641, 713), (638, 710), (640, 719)):
            send(f"move {x} {y}")
        send("button 272 1"); send("button 272 0")
        wait(lambda: lines("desktop").count("DESKTOP_CLICK") == (2 if args.lower_reserve else 1), "underlying independent desktop click")
        assert "DOCK_CLICK" not in lines("dock") and lines("dock").count("HELD 1") == 1
        assert "FINISHED 1" not in lines("dock")
        send("move 710 719")
        wait(lambda: has("dock", "FINISHED 1"), "leave current icon projection")
        arm(2)
        send("move 640 719")
        wait(lambda: has("dock", "HELD 2"), "second genuine entry")
        if args.lock:
            (root / "private-lock-fixture").touch(mode=0o600)
            env["MOSAIC_EDGE_TEST_ROOT"] = str(root)
            launch("lock", [args.lock])
            wait(lambda: has("lock", "LOCKED") and has("dock", "FINISHED 2"), "private lock teardown")
        elif args.randr:
            sp.run([args.randr, "--output", "HEADLESS-1", "--off"], env=env, check=True, timeout=3)
            wait(lambda: has("dock", "FINISHED 2"), "output removal")
        else:
            dock.stdin.write("unmap\n"); dock.stdin.flush()
            wait(lambda: has("dock", "FINISHED 2"), "surface unmap lifecycle")
            stop(dock)
            assert comp.poll() is None and desktop.poll() is None
            send("button 272 1"); send("button 272 0")
            wait(lambda: lines("desktop").count("DESKTOP_CLICK") == (3 if args.lower_reserve else 2), "click after owner exit")
    else:
        send("move 640 680"); send("move 640 719")
        send("button 272 1"); send("button 272 0")
        wait(lambda: has("desktop", "DESKTOP_CLICK"), "stock click")
        assert not any(s.startswith(("ARM ", "HELD ")) for s in lines("dock"))
    print(json.dumps({"stock": args.stock, "dock": lines("dock"), "desktop": lines("desktop"),
                      "teardown": "lock" if args.lock else "output" if args.randr else "unmap",
                      "private_output": [1280, 720], "lower_reserve": args.lower_reserve}, ensure_ascii=False))


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    for arg in ("labwc", "probe", "pointer"):
        parser.add_argument("--" + arg, required=True, type=Path)
    parser.add_argument("--stock", action="store_true")
    parser.add_argument("--lower-reserve", action="store_true")
    lifecycle = parser.add_mutually_exclusive_group()
    lifecycle.add_argument("--lock", type=Path)
    lifecycle.add_argument("--randr", type=Path)
    args = parser.parse_args()
    with tempfile.TemporaryDirectory(prefix="mosaic-edge-", dir="/tmp") as d, ExitStack() as stack:
        try:
            run(args, Path(d), stack)
        except Exception:
            for log in sorted(Path(d).glob("*.log")) + sorted(Path(d).glob("*.err")):
                print(log.name, log.read_text()[-1900:], file=sys.stderr)
            raise
