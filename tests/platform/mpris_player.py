"""Export a silent MPRIS player on the check's private D-Bus session."""

from pathlib import Path
import signal
import sys

from gi.repository import Gio, GLib, GLibUnix


PATH = "/org/mpris/MediaPlayer2"
ROOT = "org.mpris.MediaPlayer2"
PLAYER = ROOT + ".Player"
INTROSPECTION = Gio.DBusNodeInfo.new_for_xml(f"""
<node>
  <interface name="{ROOT}">
    <property name="Identity" type="s" access="read"/>
  </interface>
  <interface name="{PLAYER}">
    <method name="Play"/>
    <method name="Pause"/>
    <method name="Next"/>
    <method name="Previous"/>
    <property name="PlaybackStatus" type="s" access="read"/>
    <property name="Metadata" type="a{{sv}}" access="read"/>
    <property name="CanControl" type="b" access="read"/>
    <property name="CanPlay" type="b" access="read"/>
    <property name="CanPause" type="b" access="read"/>
    <property name="CanGoNext" type="b" access="read"/>
    <property name="CanGoPrevious" type="b" access="read"/>
  </interface>
</node>
""")


def serve(name, identity, events_path):
    bus = Gio.bus_get_sync(Gio.BusType.SESSION)
    loop = GLib.MainLoop()
    tracks = ("First Movement", "Second Movement")
    track = 0

    def metadata():
        return GLib.Variant("a{sv}", {
            "mpris:trackid": GLib.Variant("o", f"{PATH}/track/{track}"),
            "xesam:title": GLib.Variant("s", tracks[track]),
            "xesam:artist": GLib.Variant("as", ["Mosaic Quartet", identity]),
        })

    properties = {
        ROOT: {"Identity": GLib.Variant("s", identity)},
        PLAYER: {
            "PlaybackStatus": GLib.Variant("s", "Stopped"),
            "Metadata": metadata(),
            **{key: GLib.Variant("b", True) for key in (
                "CanControl", "CanPlay", "CanPause", "CanGoNext", "CanGoPrevious",
            )},
        },
    }

    def record(event):
        with events_path.open("a") as events:
            events.write(event + "\n")

    def read_property(_bus, _sender, _path, interface, prop):
        return properties[interface][prop]

    def update(property_name, value):
        properties[PLAYER][property_name] = value
        bus.emit_signal(None, PATH, "org.freedesktop.DBus.Properties", "PropertiesChanged",
                        GLib.Variant("(sa{sv}as)", (PLAYER, {property_name: value}, [])))

    def advance_track():
        nonlocal track
        track = 1 - track
        update("Metadata", metadata())
        return GLib.SOURCE_CONTINUE

    def method_call(_bus, _sender, _path, _interface, method, _parameters, invocation):
        if method in ("Play", "Pause"):
            update("PlaybackStatus", GLib.Variant("s", "Playing" if method == "Play" else "Paused"))
        else:
            advance_track()
        invocation.return_value(GLib.Variant("()", ()))
        destination = invocation.get_message().get_destination()
        record(method if destination == bus.get_unique_name() else f"{method} sent to {destination}")

    for interface in INTROSPECTION.interfaces:
        bus.register_object_with_closures2(PATH, interface, method_call, read_property, None)
    GLibUnix.signal_add(GLib.PRIORITY_DEFAULT, signal.SIGUSR1, advance_track)
    owner_id = Gio.bus_own_name_on_connection(
        bus, ROOT + "." + name, Gio.BusNameOwnerFlags.DO_NOT_QUEUE,
        lambda *_: record("ready"), lambda *_: loop.quit(),
    )
    loop.run()
    Gio.bus_unown_name(owner_id)


if __name__ == "__main__":
    serve(sys.argv[1], sys.argv[2], Path(sys.argv[3]))
