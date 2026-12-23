"""Semantic GTK test interaction. Works only with an explicitly isolated private bus."""
import shutil
import subprocess
import time
from pathlib import Path
from urllib.parse import unquote
from gi.repository import Gio, GLib

APP = "org.mosaic.Settings"
REG = "org.a11y.atspi.Registry"
ROOT = "/org/a11y/atspi/accessible/root"
ACC = "org.a11y.atspi.Accessible"
ACT = "org.a11y.atspi.Action"
CMP = "org.a11y.atspi.Component"
VAL = "org.a11y.atspi.Value"
PROP = "org.freedesktop.DBus.Properties"
DBUS = "org.freedesktop.DBus"


class Actions:
    def __init__(self, env, wait, wtype=None):
        endpoint = env.get("AT_SPI_BUS_ADDRESS", "")
        runtime = Path(env["XDG_RUNTIME_DIR"])
        if (endpoint != env.get("DBUS_SESSION_BUS_ADDRESS")
            or endpoint != env.get("DBUS_SYSTEM_BUS_ADDRESS")
            or not endpoint.startswith("unix:path=") or ";" in endpoint):
            raise ValueError("A single private session, system and accessibility bus is required")
        p = Path(unquote(endpoint[10:].split(",")[0]))
        if (not p.is_absolute() or not p.is_socket() or
            not (p.parent.resolve() == runtime.resolve() and
                 runtime.parent.name.startswith("mosaic-device-test-")
                 or p.parent.name.startswith("mosaic-private-bus-") and
                 runtime.parent.name.startswith("mosaic-vertical-"))):
            raise ValueError("The accessibility test cannot operate on a personal session")
        self.wait = wait
        self.env = env
        self.wtype = wtype or shutil.which("wtype", path=env.get("PATH", ""))
        self.bus = Gio.DBusConnection.new_for_address_sync(endpoint,
            Gio.DBusConnectionFlags.AUTHENTICATION_CLIENT |
            Gio.DBusConnectionFlags.MESSAGE_BUS_CONNECTION, None, None)

    def call(self, bus, path, iface, method, variant=None):
        answer = self.bus.call_sync(bus, path, iface, method, variant, None,
            Gio.DBusCallFlags.NO_AUTO_START, 1400, None).unpack()
        return answer[0] if answer else None

    def pid(self, owner):
        return self.call(DBUS, "/org/freedesktop/DBus", DBUS, "GetConnectionUnixProcessID",
                         GLib.Variant("(s)", (owner,)))

    def find(self, names, iface=None, *, prefix=False, suffix="", app=APP, role=None, focusable=False, within=None):
        if app not in (APP, "org.mosaic.Shell1"):
            raise ValueError("Not a fixture UI")
        names = (names,) if isinstance(names, str) else tuple(names)
        try:
            pid = self.pid(app)
            owners = [bus for bus, _ in self.call(REG, ROOT, ACC, "GetChildren")
                      if self.pid(bus) == pid]
            for bus in owners:
                queue, seen = [ROOT], {ROOT}
                for p in queue:
                    kids = self.call(bus, p, ACC, "GetChildren")
                    for dst, child in kids:
                        if dst == bus and child not in seen and len(queue) < 1800:
                            seen.add(child); queue.append(child)
                entries = self.call(bus, "/org/a11y/atspi/cache", "org.a11y.atspi.Cache", "GetItems")
                parents = {v[0][1]: v[2][1] for v in entries}
                def chain(node):
                    for _ in range(5):
                        if node not in parents:
                            break
                        yield node
                        node = parents[node]
                anchors = []
                if within:
                    anchors = [list(chain(v[0][1])) for v in entries if v[0][1] in seen and v[6] == within]
                    if not anchors:
                        continue
                hits = []
                for item in entries:
                    (dest, path), _, _, _, _, interfaces, name, *_ = item
                    if role is not None and item[7] not in ((role,) if isinstance(role, int) else role):
                        continue
                    if dest != bus or path not in seen or (iface and iface not in interfaces):
                        continue
                    if not (any(name.startswith(n) for n in names) if prefix else name in names):
                        continue
                    if not name.endswith(suffix):
                        continue
                    if focusable and not self.call(bus, path, ACC, "GetState")[0] & (1 << 11):
                        continue
                    if iface == ACT:
                        if not self.call(bus, path, ACC, "GetState")[0] & (1 << 24): # SENSITIVE
                            continue
                        actions = self.call(bus, path, ACT, "GetActions")
                        if not any(a[0].lower() in ("click", "activate", "toggle", "press") for a in actions):
                            kind = self.call(bus, path, ACC, "GetRoleName")
                            if len(actions) != 1 or kind not in (
                                "button", "push button", "toggle button", "check box", "switch", "menu item"):
                                continue
                    if not within:
                        return bus, path
                    # Pair an action with a text sibling in the same row, never
                    # with a global first match from a different device/profile.
                    own = list(chain(path))
                    distances = [i+j for anchor in anchors for i, ap in enumerate(anchor)
                                 for j, op in enumerate(own) if ap == op]
                    if distances:
                        hits.append((min(distances), path))
                hits.sort()
                if hits and (len(hits) == 1 or hits[0][0] < hits[1][0]):
                    return bus, hits[0][1]
        except GLib.Error:
            # Objects and their subtrees can disappear during page changes.
            pass
        return None

    def has(self, names, **opts):
        return self.find(names, **opts) is not None

    def target(self, names, iface, opts):
        try:
            return self.wait(lambda: self.find(names, iface, **opts))
        except TimeoutError as e:
            raise TimeoutError(f"Native control not present: {names!r}") from e

    def press(self, names, **opts):
        bus, p = self.target(names, ACT, opts)
        actions = self.call(bus, p, ACT, "GetActions")
        # Prefer click/activate. Never retry a performed action.
        index = next((i for i, a in enumerate(actions) if a[0].lower() in ("click", "activate", "toggle", "press")), None)
        if index is None and len(actions) == 1:
            index = 0
        assert index is not None, (names, actions)
        assert self.call(bus, p, ACT, "DoAction", GLib.Variant("(i)", (index,))), names

    def focus(self, names, **opts):
        bus, path = self.target(names, CMP, dict(opts, focusable=True))
        try:
            if self.call(bus, path, CMP, "GrabFocus"):
                return
        except GLib.Error as err:
            if "NotSupported" not in str(err):
                raise
        # The GTK Wayland bridge need not implement GrabFocus. Send only Tab
        # on the fixture compositor, and verify focus on the intended AT-SPI node.
        assert self.wtype and self.env.get("WLR_BACKENDS") == "headless", names
        for _ in range(160):
            if self.call(bus, path, ACC, "GetState")[0] & (1 << 12):
                return
            subprocess.run([self.wtype, "-k", "Tab"], env=self.env, check=True, timeout=3)
            time.sleep(.025)
        raise AssertionError(f"Native keyboard focus did not reach {names!r}")

    def value(self, names, number, **opts):
        bus, path = self.target(names, VAL, opts)
        self.call(bus, path, PROP, "Set", GLib.Variant("(ssv)",
            (VAL, "CurrentValue", GLib.Variant("d", float(number)))))
