"""Receive file offers in a separate GTK process."""

import json
from pathlib import Path
import sys

import gi

gi.require_version("Gtk", "4.0")
gi.require_version("Gdk", "4.0")
from gi.repository import Gdk, GLib, Gtk


def activate(app, report, cut_file):
    window = Gtk.ApplicationWindow(application=app, title="File transfer receiver",
                                   default_width=240, default_height=180)
    window.set_child(Gtk.Label(label="Drop files or press Ctrl+V"))

    def record(kind, value):
        with report.open("a") as output:
            output.write(json.dumps([kind, value]) + "\n")

    def record_files(kind, files):
        record(kind, [file.get_uri() for file in files.get_files()])

    def dropped(_target, files, _x, _y):
        record_files("drag", files)
        return True

    target = Gtk.DropTarget.new(Gdk.FileList.__gtype__, Gdk.DragAction.COPY)
    target.connect("drop", dropped)
    window.add_controller(target)

    def receive_files(clipboard, result):
        try:
            record_files("paste", clipboard.read_value_finish(result))
        except GLib.Error as error:
            record("paste-error", error.message)

    def receive_text(clipboard, result):
        try:
            record("text", clipboard.read_text_finish(result))
        except GLib.Error as error:
            record("paste-error", error.message)

    def receive_cut_flag(clipboard, result):
        try:
            stream, _ = clipboard.read_finish(result)
            stream.read_bytes_async(1, GLib.PRIORITY_DEFAULT, None, read_cut_flag)
        except GLib.Error as error:
            record("paste-error", error.message)

    def read_cut_flag(stream, result):
        try:
            record("cut-flag", stream.read_bytes_finish(result).get_data().decode("ascii"))
        except GLib.Error as error:
            record("paste-error", error.message)

    def clipboard_key(_keys, keyval, _keycode, state):
        if not state & Gdk.ModifierType.CONTROL_MASK:
            return False
        clipboard = window.get_clipboard()
        if keyval in (Gdk.KEY_x, Gdk.KEY_X):
            clipboard.set_content(Gdk.ContentProvider.new_union([
                Gdk.ContentProvider.new_for_bytes("text/uri-list", GLib.Bytes.new(
                    (cut_file.as_uri() + "\r\n").encode("utf-8"))),
                Gdk.ContentProvider.new_for_bytes("application/x-kde-cutselection", GLib.Bytes.new(b"1")),
            ]))
            return True
        if keyval not in (Gdk.KEY_v, Gdk.KEY_V):
            return False
        if state & Gdk.ModifierType.SHIFT_MASK:
            clipboard.read_text_async(None, receive_text)
        elif state & Gdk.ModifierType.ALT_MASK:
            clipboard.read_async(["application/x-kde-cutselection"], GLib.PRIORITY_DEFAULT,
                                 None, receive_cut_flag)
        elif not clipboard.get_formats().contain_mime_type("text/uri-list"):
            record("paste-error", "Clipboard does not offer text/uri-list")
        else:
            clipboard.read_value_async(Gdk.FileList.__gtype__, GLib.PRIORITY_DEFAULT, None,
                                       receive_files)
        return True

    keys = Gtk.EventControllerKey.new()
    keys.connect("key-pressed", clipboard_key)
    window.add_controller(keys)
    window.present()


app = Gtk.Application(application_id="org.mosaic.TransferReceiver")
app.connect("activate", activate, Path(sys.argv[1]), Path(sys.argv[2]))
raise SystemExit(app.run(sys.argv[:1]))
