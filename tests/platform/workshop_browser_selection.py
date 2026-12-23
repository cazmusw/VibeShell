"""Opt-in public metadata-only check, inside an already isolated Wayland/DBus session.
Pass the shipped anonymous browser source and its official browse URL as arguments.
No login, subscription, wallpaper download, browser script or cookie acceptance."""
import os
from pathlib import Path
import runpy
import sys
import time
from gi.repository import GLib
import gi
gi.require_version("Gtk","3.0")
from gi.repository import Gtk

root=Path(os.environ["MOSAIC_TEST_LIBRARY_ROOT"]).resolve()
if (not str(root).startswith("/tmp/mosaic-wallpaper-smoke-")
        or not Path(os.environ["XDG_RUNTIME_DIR"]).resolve().is_relative_to(root)
        or str(root) not in os.environ["DBUS_SESSION_BUS_ADDRESS"]):
    raise RuntimeError("Private test compositor required")

def descendants(w):
    yield w
    if isinstance(w,Gtk.Container):
        for c in w.get_children():
            yield from descendants(c)

start=time.monotonic()
def interact():
    windows=[w for w in Gtk.Window.list_toplevels() if w.get_visible()]
    form=next((w for w in windows if isinstance(w,Gtk.Dialog)),None)
    if form:
        picks=[b for b in descendants(form) if isinstance(b,Gtk.Button) and b.get_label()]
        if picks:
            (root/"gui-ready").touch()
            if (root/"captured").is_file(): picks[0].clicked();return False
    elif time.monotonic()-start>3:
        for w in windows:
            for b in descendants(w):
                if isinstance(b,Gtk.Button) and "links on this page" in (b.get_label() or ""):
                    b.clicked();break
    return True
GLib.timeout_add_seconds(2,interact)
sys.exit(runpy.run_path(sys.argv[1])["main"](sys.argv[2]))
