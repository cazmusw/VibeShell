"""Read-only Mosaic Services1 snapshots for native_device_pages.py (never a system bus)."""
import os
from pathlib import Path
from gi.repository import Gio, GLib

BUS = "org.mosaic.Services1"
PATH = "/org/mosaic/Services1"
SNAPSHOTS = {
    "GetWifi": """available=true
enabled=true
hardware_enabled=true
[[adapters]]
path="/test/radio0"
name="Test radio"
managed=true
last_scan=20
[[adapters.networks]]
ssid=[84,101,115,116]
name="Test SSID"
protection="secured"
strength=72
connected=true
""",
    "GetBluetooth": """available=true
pairing_enabled=true
owner=":1.101"
[[adapters]]
path="/test/radio0"
name="Test controller"
powered=true
discovering=false
searching=false
[[adapters.devices]]
path="/test/radio0/headphones"
name="Test headphones"
address="00:00:00:00:00:01"
paired=true
connected=true
battery=84
""",
    "GetBrightness": """access="ready"
owner=":1.101"
session="test"
[[devices]]
name="Test panel"
identity="test"
level=62
max=100
percent=62
""",
    "GetAudio": """available=true
revision=1
default_sink="out1"
default_source=""
sources=[]
[[sinks]]
name="out1"
description="Test speaker"
volume=54
muted=false
channels=[35400,35400]
balance=100
""",
    "GetPower": """upower_available=true
on_battery=true
battery_present=true
[battery]
percent=74
state="discharging"
seconds=1800
[profiles]
owner=":1.101"
offered=["power-saver","balanced","performance"]
active="balanced"
degraded=false
""",
}


def run():
    runtime = Path(os.environ["XDG_RUNTIME_DIR"])
    address = "unix:path=" + str(runtime / "session-bus")
    if (not runtime.parent.name.startswith("mosaic-device-test-")
        or os.environ.get("DBUS_SESSION_BUS_ADDRESS") != address
        or os.environ.get("DBUS_SYSTEM_BUS_ADDRESS") != address):
        raise SystemExit("Private test bus required")
    info = Gio.DBusNodeInfo.new_for_xml("<node><interface name='" + BUS + "'>"
        + "".join("<method name='" + k + "'><arg type='s' direction='out'/></method>"
                  for k in SNAPSHOTS) + "</interface></node>")
    bus = Gio.DBusConnection.new_for_address_sync(address, Gio.DBusConnectionFlags.AUTHENTICATION_CLIENT
        | Gio.DBusConnectionFlags.MESSAGE_BUS_CONNECTION, None, None)
    def read(_bus, _name, _path, _iface, method, _args, invocation):
        invocation.return_value(GLib.Variant("(s)", (SNAPSHOTS[method],)))
    bus.register_object_with_closures2(PATH, info.interfaces[0], read, None, None)
    shell = Gio.DBusNodeInfo.new_for_xml("""<node><interface name="org.mosaic.Shell1">
        <method name="GetConfig"><arg type="t" direction="out"/><arg type="s" direction="out"/></method>
        <method name="ApplyPatch"><arg type="t" direction="in"/><arg type="s" direction="in"/><arg type="t" direction="out"/><arg type="s" direction="out"/></method>
        </interface></node>""")
    revision = 1
    language = "system"
    mode, incompatible = "dark", False
    def snapshot():
        return f"schema_version={999 if incompatible else 2}\nrevision={revision}\npins=[]\n[dock]\npreferred_output='DP-1'\n[theme]\nmode='{mode}'\nradius=6\n[general]\nlanguage='{language}'\n"
    def current(_bus, _name, _path, _iface, method, _args, invocation):
        if method=="ApplyPatch":
            (runtime/"unexpected-shell-writes").touch()
            invocation.return_dbus_error("org.mosaic.Fixture.UnexpectedWrite","This test allows no shell mutations")
            return
        invocation.return_value(GLib.Variant("(ts)", (revision,snapshot())))
    bus.register_object_with_closures2("/org/mosaic/Shell1", shell.interfaces[0], current, None, None)
    owner = Gio.bus_own_name_on_connection(bus,"org.mosaic.Shell1",Gio.BusNameOwnerFlags.DO_NOT_QUEUE,None,None)
    def release_shell():
        nonlocal language, revision, owner, mode, incompatible
        preview_file=runtime/"preview-fixture-command"
        if preview_file.exists():
            command=preview_file.read_text().strip()
            assert command in ("loss","reconnect","related","incompatible","valid")
            if command=="loss" and owner is not None:
                Gio.bus_unown_name(owner); owner=None
            elif command=="reconnect" and owner is None:
                owner=Gio.bus_own_name_on_connection(bus,"org.mosaic.Shell1",Gio.BusNameOwnerFlags.DO_NOT_QUEUE,None,None)
            elif command in ("related","incompatible","valid"):
                if command=="related": mode="light"
                if command=="incompatible": incompatible=True
                if command=="valid": mode="dark"; incompatible=False
                revision+=1
                bus.emit_signal(None,"/org/mosaic/Shell1","org.mosaic.Shell1","ConfigChanged",GLib.Variant("(ts)",(revision,snapshot())))
            bus.flush_sync(None)
            preview_file.unlink()

        language_file=runtime/"fixture-language"
        if language_file.exists():
            preference=language_file.read_text().strip()
            assert preference in ("ru","en","system")
            language=preference;revision+=1
            bus.emit_signal(None,"/org/mosaic/Shell1","org.mosaic.Shell1","ConfigChanged",GLib.Variant("(ts)",(revision,snapshot())))
            language_file.unlink()
        marker = runtime/"stop-shell-fixture"
        if not marker.exists():
            return True
        if owner is not None:
            Gio.bus_unown_name(owner);owner=None
        bus.flush_sync(None)
        marker.unlink()
        return False
    GLib.timeout_add(50, release_shell)
    loop = GLib.MainLoop()
    Gio.bus_own_name_on_connection(bus, BUS, Gio.BusNameOwnerFlags.DO_NOT_QUEUE,
        lambda *_: print("ready", flush=True), lambda *_: loop.quit())
    loop.run()


if __name__ == "__main__":
    run()
