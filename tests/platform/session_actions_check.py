"""Verify session confirmations with inert logind and UWSM fixtures."""

import json
from pathlib import Path
import select
import subprocess
import time
import tomllib

from gi.repository import Gio, GLib


LOGIN = "org.freedesktop.login1"
SYSTEMD = "org.freedesktop.systemd1"
SYSTEMD_PATH = "/org/freedesktop/systemd1"
UNIT_PATH = f"{SYSTEMD_PATH}/unit/labwc_fixture"
COMPOSITOR = "wayland-wm@labwc.desktop.service"


class Fixture:
    def __init__(self, address):
        flags = (Gio.DBusConnectionFlags.AUTHENTICATION_CLIENT
                 | Gio.DBusConnectionFlags.MESSAGE_BUS_CONNECTION)
        self.connection = Gio.DBusConnection.new_for_address_sync(address, flags, None, None)
        self.calls = []
        self.permission = "yes"
        self.main_pid = 0

        power_methods = "".join(
            f'<method name="Can{name}"><arg type="s" direction="out"/></method>'
            f'<method name="{name}"><arg type="b" direction="in"/></method>'
            for name in ("Suspend", "Reboot", "PowerOff")
        )
        self.register(LOGIN, "/org/freedesktop/login1", power_methods)
        self.register(SYSTEMD, SYSTEMD_PATH,
                      '<method name="GetUnit"><arg type="s" direction="in"/>'
                      '<arg type="o" direction="out"/></method>'
                      '<method name="StopUnit"><arg type="s" direction="in"/>'
                      '<arg type="s" direction="in"/><arg type="o" direction="out"/></method>')
        self.object(UNIT_PATH, f"{SYSTEMD}.Service",
                    '<property name="MainPID" type="u" access="read"/>')

    def object(self, path, interface, members):
        info = Gio.DBusNodeInfo.new_for_xml(
            f'<node><interface name="{interface}">{members}</interface></node>'
        )
        self.connection.register_object(path, info.interfaces[0], self.method, self.property, None)

    def register(self, name, path, members):
        self.object(path, f"{name}.Manager", members)
        reply = self.connection.call_sync(
            "org.freedesktop.DBus", "/org/freedesktop/DBus", "org.freedesktop.DBus",
            "RequestName", GLib.Variant("(su)", (name, 4)), None,
            Gio.DBusCallFlags.NO_AUTO_START, 2000, None)
        assert reply.unpack() == (1,)

    def method(self, connection, sender, path, interface, name, params, reply):
        self.calls.append((name, params.unpack()))
        if name.startswith("Can"):
            result = GLib.Variant("(s)", (self.permission,))
        elif name == "GetUnit":
            result = GLib.Variant("(o)", (UNIT_PATH,))
        elif name == "StopUnit":
            result = GLib.Variant("(o)", (f"{SYSTEMD_PATH}/job/1",))
        else:
            result = GLib.Variant("()", ())
        reply.return_value(result)

    def property(self, connection, sender, path, interface, name):
        self.calls.append((name, ()))
        return GLib.Variant("u", self.main_pid)

    def dispatch(self):
        context = GLib.MainContext.default()
        while context.pending():
            context.iteration(False)


def run(args, env, ctl, wait, compositor_pid):
    # Neither machine power nor the user manager may reach a real bus.
    address = env["DBUS_SESSION_BUS_ADDRESS"]
    assert env["DBUS_SYSTEM_BUS_ADDRESS"] == address
    fixture = Fixture(address)
    output = Path(args.report).parent
    ctl("power", "show", "HEADLESS-1")
    wait(lambda: (state := tomllib.loads(ctl("dialog", "state").stdout))["mapped"]
         and state["kind"] == "power")

    with subprocess.Popen([args.pointer, "1280", "720"], env=env, stdin=subprocess.PIPE,
                          stdout=subprocess.PIPE, text=True, bufsize=1) as pointer:
        def click(x, y):
            for command in (f"move {x} {y}", "button 272 1", "button 272 0"):
                pointer.stdin.write(command + "\n")
                pointer.stdin.flush()
                assert select.select([pointer.stdout], [], [], 3)[0]
                assert pointer.stdout.readline().strip() == "ok"
            time.sleep(.15)

        def capture(name):
            subprocess.run([args.grim, "-o", "HEADLESS-1", output / name],
                           env=env, check=True, timeout=5)

        def choose(y):
            click(785, 154)
            click(780, y)

        def expect(*events):
            def reached():
                fixture.dispatch()
                return len(fixture.calls) >= len(events)

            wait(reached, seconds=4)
            assert fixture.calls == list(events), fixture.calls
            fixture.calls.clear()

        try:
            click(785, 154)
            capture("preview-session-menu.png")
            click(780, 413)
            capture("preview-session-confirmation.png")
            click(681, 245)
            fixture.dispatch()
            assert fixture.calls == [], fixture.calls

            choose(366)
            click(789, 245)
            expect(("CanReboot", ()), ("Reboot", (False,)))

            fixture.permission = "challenge"
            choose(413)
            click(789, 245)
            expect(("CanPowerOff", ()))
            fixture.permission = "yes"
            choose(413)
            click(789, 245)
            expect(("CanPowerOff", ()), ("PowerOff", (False,)))

            fixture.main_pid = compositor_pid + 1
            choose(314)
            click(789, 245)
            expect(("GetUnit", (COMPOSITOR,)), ("MainPID", ()))
            fixture.main_pid = compositor_pid
            choose(314)
            click(789, 245)
            expect(("GetUnit", (COMPOSITOR,)), ("MainPID", ()),
                   ("StopUnit", (COMPOSITOR, "fail")))
        finally:
            pointer.stdin.write("quit\n")
            pointer.stdin.flush()
            assert pointer.wait(timeout=3) == 0

    ctl("dialog", "close")
    result = {"passed": True, "cancel_sends_no_request": True, "confirmed_reboot": True,
              "confirmed_power_off": True, "authorization_required_blocks_power_off": True,
              "other_compositor_blocks_logout": True, "confirmed_current_labwc_logout": True}
    (output / "session-actions.json").write_text(json.dumps(result, indent=2) + "\n")
    print(json.dumps(result), flush=True)
