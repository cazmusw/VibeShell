"""Exercise the actual standalone GTK routes, including provider-loss and accessibility.

Run as an ordinary user with PyGObject, Labwc, bubblewrap and at-spi2-registryd:
  python3 tests/platform/native_device_pages.py /path/to/mosaic-settings en|ru
Tests use private HOME, D-Bus (system and session), headless Wayland and snapshots.
No real hardware, lock, login session or audio controls are touched.
"""
import os
import shutil
import subprocess
import sys
import tempfile
import time
from pathlib import Path
from gi.repository import Gio, GLib
from native_device_actions import Actions

HERE = Path(__file__).resolve().parent
BASE = Path("/run/current-system/sw")
ROOT = "/org/a11y/atspi/accessible/root"
ACC = "org.a11y.atspi.Accessible"
CACHE = "org.a11y.atspi.Cache"
NAME = "org.mosaic.Settings"
LANG = {"wifi": ("Connected · Secured", "Подключено · Защищённая"),
        "bluetooth": ("Turn off Bluetooth", "Выключить Bluetooth"),
        "brightness": ("Screen brightness", "Яркость экрана"),
        "audio": ("Output volume", "Громкость выхода"),
        "media": ("Next track", "Следующий трек"),
        "power": ("Balanced · Active", "Сбалансированный · Активен")}
DATA = {"wifi": "Test SSID", "bluetooth": "Test headphones", "brightness": "62%",
        "audio": "Test speaker", "media": "First Movement", "power": "74%"}


def tool(name, store=None):
    if p := shutil.which(name):
        return p
    if store and (items := sorted(Path("/nix/store").glob(store))):
        return str(items[-1])
    raise SystemExit("Missing test prerequisite: " + name)


def main(binary, locale, design_out=None, workbench=False, navigation=False, previews=False):
    assert os.getuid() and binary.is_file() and locale in ("en", "ru")
    with tempfile.TemporaryDirectory(prefix="mosaic-device-test-") as work:
        root = Path(work)
        for key in ["home", "run", "config", "cache", "data", "state", "empty", "labwc"]:
            (root / key).mkdir(mode=0o700)
        for f, txt in {"rc.xml": "<labwc_config/>", "environment": "", "autostart": ""}.items():
            (root / "labwc" / f).write_text(txt)
        if design_out is not None or previews:
            (root/"labwc/rc.xml").write_text('<labwc_config><windowRules><windowRule identifier="org.mosaic.Settings"><action name="Maximize"/></windowRule></windowRules></labwc_config>')
        addr = "unix:path=" + str(root / "run/session-bus")
        conf = root / "private.conf"
        conf.write_text("<busconfig><type>session</type><auth>EXTERNAL</auth><listen>"
            + addr + '</listen><policy context="default"><allow send_destination="*"/>'
            + '<allow receive_sender="*"/><allow own="*"/></policy></busconfig>')
        env = dict(PATH=str(BASE / "bin"), LANG="C.UTF-8", MOSAIC_SETTINGS_LANGUAGE=locale,
            HOME=str(root / "home"), XDG_RUNTIME_DIR=str(root / "run"),
            XDG_CONFIG_HOME=str(root / "config"), XDG_CONFIG_DIRS=str(root / "empty"),
            XDG_DATA_HOME=str(root / "data"), XDG_DATA_DIRS=str(BASE / "share"),
            XDG_STATE_HOME=str(root / "state"), XDG_CACHE_HOME=str(root / "cache"),
            DBUS_SESSION_BUS_ADDRESS=addr, DBUS_SYSTEM_BUS_ADDRESS=addr,
            GDK_BACKEND="wayland", GSK_RENDERER="cairo", WAYLAND_DISPLAY="wayland-0",
            WLR_BACKENDS="headless", WLR_HEADLESS_OUTPUTS="1", WLR_RENDERER="pixman",
            WLR_LIBINPUT_NO_DEVICES="1", GTK_A11Y="atspi", AT_SPI_BUS_ADDRESS=addr,
            GSETTINGS_BACKEND="memory", GTK_USE_PORTAL="0")
        # Nix may expose PyGObject to the script via the caller's store environment,
        # not sys.executable. Pass only immutable store directories to fixture children.
        for key in ("PYTHONPATH", "GI_TYPELIB_PATH"):
            paths = [v for v in os.environ.get(key, "").split(os.pathsep)
                     if v and Path(v).resolve().is_relative_to("/nix/store") and Path(v).is_dir()]
            if paths:
                env[key] = os.pathsep.join(paths)
        # UI evidence uses deterministic hardware metadata, never the tester’s
        # CPU, physical memory, release label or machine name.
        for file, value in {
            "cpuinfo": "processor : 0\nmodel name : Mosaic test CPU\n",
            "meminfo": "MemTotal:       4194304 kB\n",
            "hostname": "mosaic-fixture\n",
            "os-release": 'PRETTY_NAME="Mosaic test Linux"\n',
            "passwd": f"fixture:x:{os.getuid()}:{os.getgid()}:Mosaic Tester:{root / 'home'}:/bin/false\n",
        }.items():
            (root/file).write_text(value)
        sandbox = [tool("bwrap", "*-bubblewrap-*/bin/bwrap"), "--die-with-parent",
            "--unshare-pid", "--unshare-net", "--ro-bind", "/nix/store", "/nix/store",
            "--ro-bind", str(BASE), str(BASE), "--proc", "/proc", "--dev", "/dev",
            "--ro-bind",str(root/"cpuinfo"),"/proc/cpuinfo",
            "--ro-bind",str(root/"meminfo"),"/proc/meminfo",
            "--ro-bind",str(root/"hostname"),"/proc/sys/kernel/hostname",
            "--dir", "/etc", "--ro-bind",str(root/"os-release"),"/etc/os-release",
            "--ro-bind",str(root/"passwd"),"/etc/passwd","--ro-bind-try", "/etc/fonts", "/etc/fonts",
            "--tmpfs", "/tmp", "--bind", str(root), str(root),
            "--ro-bind", str(binary), "/tmp/mosaic-settings", "--", "/tmp/mosaic-settings"]
        processes = []
        def start(args, log):
            with (root / (log + ".log")).open("wb") as stream:
                p = subprocess.Popen(args, env=env, stdout=stream, stderr=stream)
            processes.append(p)
            return p
        def wait(f):
            deadline = time.monotonic() + 8
            while time.monotonic() < deadline:
                try:
                    if value := f():
                        return value
                except GLib.Error:
                    pass
                time.sleep(.08)
            raise AssertionError(f"Timed out; diagnostics: {report()}")
        def report():
            return {f.name: f.read_text(errors="replace")[-420:] for f in root.glob("*.log")}
        try:
            start([tool("dbus-daemon"), "--nofork", "--config-file=" + str(conf)], "bus")
            wait(lambda: (root / "run/session-bus").is_socket())
            bus = Gio.DBusConnection.new_for_address_sync(addr,
                Gio.DBusConnectionFlags.AUTHENTICATION_CLIENT |
                Gio.DBusConnectionFlags.MESSAGE_BUS_CONNECTION, None, None)
            def call(dest, path, iface, method, args=None):
                return bus.call_sync(dest, path, iface, method, args, None,
                    Gio.DBusCallFlags.NO_AUTO_START, 1800, None).unpack()[0]
            def owner(name):
                return call("org.freedesktop.DBus", "/org/freedesktop/DBus",
                    "org.freedesktop.DBus", "GetNameOwner", GLib.Variant("(s)", (name,)))
            start([tool("at-spi2-registryd", "*-at-spi2-core-*/libexec/at-spi2-registryd")], "a11y")
            start([tool("labwc"), "-C", str(root / "labwc")], "labwc")
            wait(lambda: (root / "run/wayland-0").is_socket())
            provider = start([sys.executable, HERE / "native_device_snapshots.py"], "fixtures")
            start([sys.executable, HERE / "mpris_player.py", "DeviceTest", "Test player",
                   root / "mpris-events"], "player")
            wait(lambda: owner("org.mosaic.Services1"))
            wait(lambda: (root / "mpris-events").exists())
            if design_out is not None:
                design_out.mkdir(parents=True, exist_ok=True)
            app = start([*sandbox, "--page", "wifi"], "settings")
            app_owner = wait(lambda: owner(NAME))
            accessible = wait(lambda: next(iter(call("org.a11y.atspi.Registry", ROOT,
                ACC, "GetChildren")), None))[0]
            def contents():
                # Warm the lazy GTK accessibility cache, then get one coherent snapshot.
                nodes, seen = [ROOT], {ROOT}
                for path in nodes:
                    for dst, child in call(accessible, path, ACC, "GetChildren"):
                        if dst == accessible and child not in seen and len(nodes) < 400:
                            seen.add(child); nodes.append(child)
                return str(call(accessible, "/org/a11y/atspi/cache", CACHE, "GetItems"))
            ui = Actions(env, wait)
            def records(*words):
                v = contents()
                missing = [s for s in words if s not in v]
                if missing:
                    (root / "expected.log").write_text(str(missing) + "\n" + str(
                        [m for m in DATA.values() if m in v]))
                return not missing
            if previews:
                from settings_previews import verify as verify_previews
                def open_preview_route(route):
                    subprocess.run([*sandbox,"--page",route],env=env,check=True,timeout=6)
                verify_previews(env, ui, wait, open_preview_route, tool)
                open_preview_route("wifi")
            if navigation:
                from settings_navigation import verify as verify_navigation
                def open_navigation_route(route):
                    subprocess.run([*sandbox,"--page",route],env=env,check=True,timeout=6)
                verify_navigation(env,ui,wait,open_navigation_route,tool,locale,design_out)
                open_navigation_route("wifi")
            if workbench:
                from settings_workbench import verify
                def open_fixture_page(route):
                    subprocess.run([*sandbox,"--page",route],env=env,check=True,timeout=6)
                verify(env,ui,wait,open_fixture_page,tool)
                from settings_apps_private import verify as verify_apps
                verify_apps(env,ui,wait,open_fixture_page,tool)
                open_fixture_page("wifi")
            if design_out is not None:
                from settings_visual import check_open_page
                wait(lambda: records(DATA["wifi"]))
                def open_page(route):
                    subprocess.run([*sandbox, "--page", route], env=env, check=True, timeout=6)
                check_open_page(env, ui, design_out, locale, tool, wait, open_page)
            for page, loc in LANG.items():
                if page != "wifi":
                    subprocess.run([*sandbox, "--page", page], env=env, check=True,
                                   timeout=6, stdout=subprocess.DEVNULL)
                wait(lambda: records(DATA[page], loc[locale == "ru"]))
                if page == "wifi":
                    ui.press(("Profiles", "Профили"))
                    wait(lambda: ui.has(("Back to networks", "К сетям")))
                    ui.press(("Back to networks", "К сетям"))
                    wait(lambda: ui.has("Test SSID"))
                assert app.poll() is None and owner(NAME) == app_owner
                print("PASS:", locale, page, "in the same Settings process", flush=True)
            provider.terminate()
            provider.wait(2)
            subprocess.run([*sandbox, "--page", "wifi"], env=env, check=True, timeout=6)
            no_service = ("NetworkManager unavailable", "NetworkManager недоступен")[locale == "ru"]
            wait(lambda: records(no_service))
            assert "Test SSID" not in contents()
            assert (root / "mpris-events").read_text().splitlines() == ["ready"]
            diagnostics = (root / "settings.log").read_text(errors="replace")
            assert not any(v in diagnostics for v in ("Gtk-CRITICAL", "Gdk-CRITICAL", "panicked at")), diagnostics
            print("PASS:", locale, "read-only private providers, truthful service loss and no control dispatch")
        finally:
            for p in reversed(processes):
                if p.poll() is None:
                    p.terminate()
            for p in reversed(processes):
                try:
                    p.wait(2)
                except subprocess.TimeoutExpired:
                    p.kill(); p.wait()


if __name__ == "__main__":
    import argparse
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    parser.add_argument("locale", choices=("ru", "en"))
    parser.add_argument("--design-out", type=Path, help="Record wide and compact Settings screenshots")
    parser.add_argument("--nixos-workbench",action="store_true",help="Exercise the packaged editor against synthetic Git; cancel before any rebuild")
    parser.add_argument("--navigation", action="store_true", help="Exercise route history, focus, draft retention and Settings pages on the private bus")
    parser.add_argument("--previews", action="store_true", help="Exercise settings previews using only the private GTK fixture")
    args = parser.parse_args()
    main(args.binary.resolve(), args.locale, args.design_out, args.nixos_workbench, args.navigation, args.previews)
