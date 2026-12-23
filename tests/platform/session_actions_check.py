"""Verify session confirmations with inert logind and UWSM fixtures."""

import json
from pathlib import Path
import subprocess

from gi.repository import Gio, GLib

from native_device_actions import Actions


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
        self.connection.register_object_with_closures2(
            path, info.interfaces[0], self.method, self.property, None
        )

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
    ui = Actions(env, wait)  # Reject personal D-Bus endpoints before creating fixtures.
    fixture = Fixture(address)
    output = Path(args.report).parent
    ctl("power", "show", "HEADLESS-1")
    menu = ("Session", "Сеанс")
    cancel = ("Cancel", "Отмена")
    power_off = ("Power off", "Выключить")
    restart = ("Restart", "Перезагрузить")
    logout = ("Log out", "Выйти из сеанса")

    def capture(name):
        if args.grim:
            subprocess.run([args.grim, "-o", "HEADLESS-1", output / name],
                           env=env, check=True, timeout=5)

    def choose(action):
        ui.press(menu)
        ui.press(action)
        wait(lambda: ui.has(cancel))

    def expect(*events):
        def reached():
            fixture.dispatch()
            return len(fixture.calls) >= len(events)

        wait(reached, seconds=4)
        assert fixture.calls == list(events), fixture.calls
        fixture.calls.clear()

    ui.press(menu)
    wait(lambda: ui.has(power_off))
    capture("preview-session-menu.png")
    ui.press(power_off)
    wait(lambda: ui.has(cancel))
    capture("preview-session-confirmation.png")
    ui.press(cancel)
    wait(lambda: not ui.has(cancel))
    fixture.dispatch()
    assert fixture.calls == [], fixture.calls

    choose(restart)
    ui.press(restart)
    expect(("CanReboot", ()), ("Reboot", (False,)))

    fixture.permission = "challenge"
    choose(power_off)
    ui.press(power_off)
    expect(("CanPowerOff", ()))
    wait(lambda: ui.has((
        "The system requires additional authorization for this action",
        "Система требует дополнительную авторизацию для этого действия",
    )))
    fixture.permission = "yes"
    choose(power_off)
    ui.press(power_off)
    expect(("CanPowerOff", ()), ("PowerOff", (False,)))

    fixture.main_pid = compositor_pid + 1
    choose(logout)
    ui.press(logout)
    expect(("GetUnit", (COMPOSITOR,)), ("MainPID", ()))
    wait(lambda: ui.has((
        "Logout requires a Labwc session started by UWSM",
        "Выход доступен в сеансе Labwc, запущенном через UWSM",
    )))
    fixture.main_pid = compositor_pid
    choose(logout)
    ui.press(logout)
    expect(("GetUnit", (COMPOSITOR,)), ("MainPID", ()), ("StopUnit", (COMPOSITOR, "fail")))

    close = ("Close", "Закрыть")
    ui.press(close)
    wait(lambda: not ui.has(close))
    result = {"passed": True, "cancel_sends_no_request": True, "confirmed_reboot": True,
              "confirmed_power_off": True, "authorization_required_blocks_power_off": True,
              "other_compositor_blocks_logout": True, "confirmed_current_labwc_logout": True}
    (output / "session-actions.json").write_text(json.dumps(result, indent=2) + "\n")
    print(json.dumps(result), flush=True)
