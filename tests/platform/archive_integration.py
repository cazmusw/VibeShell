#!/usr/bin/env python3
"""Check release integration on private Wayland, session bus and synthetic files. Never touches the caller's session."""

import argparse, hashlib, json, os, shutil, subprocess as sp, sys, tempfile, time, zipfile
from pathlib import Path


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("bin", type=Path)
    parser.add_argument("out", type=Path)
    parser.add_argument("--registry", type=Path, required=True)
    parser.add_argument("--schema", type=Path)
    parser.add_argument("--inner", action="store_true")
    parser.add_argument("--appearance-focus", action="store_true", help="Run the independent palette and notification checks in the same private harness.")
    a = parser.parse_args()
    if os.getuid() == 0:
        raise SystemExit("Use an unprivileged user.")
    if not a.inner:
        a.out.mkdir(parents=True, exist_ok=True)
        if any(a.out.iterdir()):
            raise SystemExit("Choose an empty output directory.")
        bw = shutil.which("bwrap")
        if not bw:
            raise SystemExit("bubblewrap required")
        outer = [
            bw,
            "--unshare-all",
            "--new-session",
            "--die-with-parent",
            "--cap-drop",
            "ALL",
            "--ro-bind",
            "/nix/store",
            "/nix/store",
            "--proc",
            "/proc",
            "--dev",
            "/dev",
            "--tmpfs",
            "/tmp",
            "--dir",
            "/home/test",
            "--dir",
            "/etc",
            "--clearenv",
        ]
        for p in ("/bin/sh", "/usr/bin/env", "/etc/fonts", "/run/current-system/sw"):
            if Path(p).exists():
                outer.extend(["--ro-bind", p, p])
        for key in ("PATH", "PYTHONPATH", "GI_TYPELIB_PATH", "LD_LIBRARY_PATH"):
            if os.environ.get(key):
                outer.extend(["--setenv", key, os.environ[key]])
        # Only a generated account mapping is visible inside the test namespace.
        for filename, line in (
            (
                "passwd",
                f"archive-test:x:{os.getuid()}:{os.getgid()}::/home/test:/bin/sh\n",
            ),
            ("group", f"archive-test:x:{os.getgid()}:\n"),
            ("nsswitch.conf", "passwd: files\ngroup: files\n"),
        ):
            f = a.out.resolve() / filename
            f.write_text(line)
            outer += ["--ro-bind", str(f), "/etc/" + filename]
        cli = []
        if a.schema:
            schema = a.schema.resolve()
            outer.extend(["--ro-bind", str(schema), str(schema)])
            cli = ["--schema", str(schema)]
        if a.appearance_focus:
            cli += ["--appearance-focus"]
            outer += ["--ro-bind", str(Path(__file__).with_name("appearance_focus.py").resolve()), "/appearance_focus.py"]
        work = "/tmp/mosaic-appearance-focus" if a.appearance_focus else "/work"
        outer += [
            "--ro-bind",
            str(a.bin.resolve()),
            "/apps",
            "--ro-bind",
            str(Path(__file__).resolve()),
            "/check.py",
            "--bind",
            str(a.out.resolve()),
            work,
            "--chdir",
            work,
            "--",
            os.path.realpath(sys.executable),
            "/check.py",
            "/apps",
            work,
            "--registry",
            str(a.registry.resolve()),
            "--inner",
            *cli,
        ]
        sp.run(outer, check=True)
        return
    root = a.out
    for d in (
        "home",
        "run",
        "cfg",
        "data",
        "state",
        "cache",
        "empty",
        "labwc",
        "fixtures",
    ):
        (root / d).mkdir(mode=0o700)
    for f in ("autostart", "environment"):
        (root / "labwc" / f).write_text("")
    (root / "labwc/rc.xml").write_text(
        '<labwc_config><windowRules><windowRule identifier="org.mosaic.Files"><action name="ToggleFullscreen"/></windowRule></windowRules></labwc_config>'
        if a.appearance_focus else "<labwc_config/>"
    )
    addr = "unix:path=" + str(root / "run/bus")
    (root / "dbus.conf").write_text(
        "<busconfig><type>session</type><auth>EXTERNAL</auth><listen>"
        + addr
        + '</listen><policy context="default"><allow send_destination="*"/><allow receive_sender="*"/><allow own="*"/></policy></busconfig>'
    )
    os.environ.update(
        HOME=str(root / "home"),
        XDG_RUNTIME_DIR=str(root / "run"),
        XDG_CONFIG_HOME=str(root / "cfg"),
        XDG_STATE_HOME=str(root / "state"),
        XDG_DATA_HOME=str(root / "data"),
        XDG_CACHE_HOME=str(root / "cache"),
        XDG_DATA_DIRS=str(root / "empty"),
        XDG_CONFIG_DIRS=str(root / "empty"),
        DBUS_SESSION_BUS_ADDRESS=addr,
        DBUS_SYSTEM_BUS_ADDRESS=addr,
        AT_SPI_BUS_ADDRESS=addr,
        GDK_BACKEND="wayland",
        GSK_RENDERER="cairo",
        WLR_BACKENDS="headless",
        WLR_HEADLESS_OUTPUTS="1",
        WLR_RENDERER="pixman",
        WLR_LIBINPUT_NO_DEVICES="1",
        WAYLAND_DISPLAY="wayland-0",
        GTK_A11Y="atspi",
        GTK_USE_PORTAL="0",
        GSETTINGS_BACKEND="keyfile",
        LANG="C.UTF-8",
        MOSAIC_LANGUAGE="en",
        MOSAIC_SETTINGS_LANGUAGE="en",
    )
    src = root / "fixtures/Release sample.zip"
    with zipfile.ZipFile(src, "w", compression=zipfile.ZIP_DEFLATED) as z:
        z.writestr("Пример.txt", "Archive integration sample\n" * 40)
    identity = hashlib.sha256(src.read_bytes()).hexdigest()
    procs = []
    logs = []

    def launch(*args):
        f = (root / (Path(args[0]).name + ".log")).open("ab")
        logs.append(f)
        p = sp.Popen(list(map(str, args)), stdout=f, stderr=f)
        procs.append(p)
        return p

    def wait(fn, desc, span=18):
        end = time.monotonic() + span
        while time.monotonic() < end:
            r = fn()
            if r:
                return r
            time.sleep(0.17)
        raise RuntimeError("Timed out: " + desc)

    def action(node):
        if not node.do_action(0):
            raise RuntimeError("Accessibility action rejected: " + str(node.get_name()))

    try:
        launch("dbus-daemon", "--nofork", "--config-file=" + str(root / "dbus.conf"))
        wait(lambda: (root / "run/bus").is_socket(), "private D-Bus")
        launch(a.registry)
        launch("labwc", "-C", root / "labwc")
        wait(lambda: (root / "run/wayland-0").is_socket(), "private Wayland")
        import gi

        gi.require_version("Atspi", "2.0")
        from gi.repository import Atspi, Gio, GLib

        Atspi.init()
        Atspi.set_timeout(1200, 2800)

        def walk(base):
            queue = [base]
            seen = set()
            for node in queue:
                if node is None or node in seen:
                    continue
                seen.add(node)
                if len(seen) > 900:
                    break
                try:
                    yield node
                    if (
                        node.get_role_name() not in ("list item",)
                        or node.get_child_count() < 50
                    ):
                        queue.extend(
                            node.get_child_at_index(i)
                            for i in range(min(140, node.get_child_count()))
                        )
                except GLib.Error:
                    pass

        def find(name, role=None, scope=None):
            while GLib.MainContext.default().pending():
                GLib.MainContext.default().iteration(False)
            for n in walk(scope or Atspi.get_desktop(0)):
                try:
                    if n.get_name() == name and (not role or n.get_role_name() == role):
                        return n
                except GLib.Error:
                    pass
            return None

        def owner(name):
            r = sp.run(
                [
                    "gdbus",
                    "call",
                    "--session",
                    "--dest",
                    "org.freedesktop.DBus",
                    "--object-path",
                    "/org/freedesktop/DBus",
                    "--method",
                    "org.freedesktop.DBus.NameHasOwner",
                    name,
                ],
                text=True,
                capture_output=True,
                timeout=3,
            )
            return r.stdout.strip() == "(true,)"

        def button(name, scope=None):
            return wait(
                lambda: find(name, "push button", scope) or find(name, "button", scope),
                name,
            )

        if a.appearance_focus:
            from appearance_focus import verify
            verify(a.bin,root,launch,wait,walk,find,owner)
            return

        # Start through Mosaic Files. No Archive Manager was running beforehand.
        assert not owner("org.mosaic.Archive")
        launch(a.bin / "mosaic-files", src)
        wait(lambda: owner("org.mosaic.Archive"), "Files launched Archive Manager")
        wait(lambda: find("Пример.txt"), "real archive listing in accessibility tree")
        sp.run(["grim", str(root / "archive.png")], check=True)
        # A normal CLI test shares the already-running instance. Activate the real dialog button.
        sp.run(
            [str(a.bin / "mosaic-archive"), "--test", "--", str(src)],
            check=True,
            timeout=8,
        )
        frm = wait(lambda: find("Test archive integrity"), "test dialog")
        action(button("OK", frm))
        con = Gio.bus_get_sync(Gio.BusType.SESSION)

        def jobs():
            v = con.call_sync(
                "org.mosaic.Archive",
                "/org/mosaic/Archive",
                "org.gtk.Actions",
                "Describe",
                GLib.Variant("(s)", ("archive-jobs",)),
                None,
                Gio.DBusCallFlags.NO_AUTO_START,
                1600,
                None,
            )
            snap = json.loads(v.unpack()[0][2][0])
            assert str(src) not in str(snap) and "Пример" not in str(snap)
            return [
                j
                for j in snap["jobs"]
                if j["kind"] == "test"
                and j["state"] == "completed"
                and j["processed"] > 0
            ]

        real = wait(jobs, "successful public verification job")
        # No mock exporter: Task Manager listens to the actual Archive application.
        launch(a.bin / "mosaic-task-manager", "--page", "storage")
        wait(lambda: find("Archive operations"), "storage integration")
        op = button("Open operation")
        wait(
            lambda: op.get_state_set().contains(Atspi.StateType.SENSITIVE),
            "specific live job",
        )
        action(op)
        wait(
            lambda: find("Archive operation progress"),
            "archive job window in accessibility tree",
        )
        # Read actual Settings UI; this only toggles the synthetic keyfile in our private HOME.
        launch(a.bin / "mosaic-settings", "--page", "archive")

        def control():
            label = "Archive actions in Mosaic Files"
            for node in walk(Atspi.get_desktop(0)):
                try:
                    if node.get_name() == label and node.get_role_name() in (
                        "switch",
                        "toggle button",
                        "check box",
                    ):
                        return node
                except GLib.Error:
                    pass
            return None

        toggle = wait(control, "archive preference switch")

        def switched():
            while GLib.MainContext.default().pending():
                GLib.MainContext.default().iteration(False)
            node = control()
            if node is None:
                return None
            node.clear_cache()
            return node.get_state_set().contains(Atspi.StateType.CHECKED)

        def flip():
            node = control()
            actions = [node.get_action_name(i) for i in range(node.get_n_actions())]
            for i, action_name in enumerate(actions):
                if action_name.lower() in (
                    "activate",
                    "toggle",
                    "click",
                ) and node.do_action(i):
                    return
            # Navigate the actual window normally when GTK exports no switch action.
            for _ in range(35):
                sp.run(["wtype", "-k", "Tab"], check=True, timeout=4)
                time.sleep(0.04)
                node.clear_cache()
                if node.get_state_set().contains(Atspi.StateType.FOCUSED):
                    sp.run(["wtype", "-k", "space"], check=True, timeout=4)
                    return
            raise RuntimeError(f"Switch did not accept action or Tab: {actions}")

        was = switched()
        flip()
        wait(lambda: switched() is (not was), "settings switch changed")
        flip()
        wait(lambda: switched() is was, "settings switch restored")
        assert hashlib.sha256(src.read_bytes()).hexdigest() == identity
        result = {
            "through_files": True,
            "archive_member_via_atspi": True,
            "integrity_job": real,
            "task_manager_jump": True,
            "settings_toggle_roundtrip": True,
            "source_sha256": identity,
        }
        (root / "report.json").write_text(json.dumps(result, indent=2))
        print(json.dumps(result))
    finally:
        for p in reversed(procs):
            if p.poll() is None:
                p.terminate()
        for p in reversed(procs):
            try:
                p.wait(2)
            except sp.TimeoutExpired:
                p.kill()
                p.wait(1)
        for f in logs:
            f.close()


if __name__ == "__main__":
    main()
