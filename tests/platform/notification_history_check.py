"""Verify notification history and Do Not Disturb in an isolated Labwc session."""

import json
from pathlib import Path
import select
import subprocess
import sys
import time
import tomllib

from gi.repository import Gio, GLib

from notice_geometry import LIGHT_CARD, LIGHT_FOCUS, cards, focus_on_content

from notifications_check import BUS, SERVICE, Client, dispatch, image_file, image_hint, shows_color


def run(args, env, children, ctl, wait, config_file):
    sender = Client(env["DBUS_SESSION_BUS_ADDRESS"])
    wait(lambda: sender.call("NameHasOwner", "(s)", (SERVICE,), service=BUS) == (True,))
    sender.subscribe()

    def settings():
        return tomllib.loads(ctl("config", "get").stdout)["general"]

    def dialog():
        return tomllib.loads(ctl("dialog", "state").stdout)

    def open_history():
        ctl("notifications", "show", "HEADLESS-1")
        wait(lambda: (state := dialog())["mapped"] and state["kind"] == "notifications"
             and state["connector"] == "HEADLESS-1")
        wait(lambda: capture(page) != desktop)

    def close_history():
        ctl("dialog", "close")
        wait(lambda: not dialog()["mapped"])

    def capture(geometry):
        return subprocess.check_output([args.grim, "-g", geometry, "-"], env=env, timeout=5)

    def stays(geometry, expected, message):
        # History refreshes asynchronously, so allow a presentation after the change.
        until = time.monotonic() + .4
        while time.monotonic() < until:
            assert capture(geometry) == expected, message
            time.sleep(.05)

    def closed(notification, reason):
        def received():
            dispatch()
            return any(event[0] == "NotificationClosed" and event[1][0] == notification
                       for event in sender.events)

        try:
            wait(received, seconds=4)
        except TimeoutError as error:
            raise AssertionError(f"notification {notification} did not close") from error
        assert ("NotificationClosed", (notification, reason)) in sender.events, sender.events

    assert settings().get("do_not_disturb") is False, "Do Not Disturb must default to off"
    ctl("config", "set", "theme.mode='light'\ngeneral.reduced_motion=true")
    pointer = subprocess.Popen([args.pointer, "1280", "720"], env=env, stdin=subprocess.PIPE,
                               stdout=subprocess.PIPE, text=True, bufsize=1)
    children.append(pointer)

    def pointer_command(command):
        pointer.stdin.write(command + "\n")
        pointer.stdin.flush()
        assert select.select([pointer.stdout], [], [], 3)[0], command
        assert pointer.stdout.readline().strip() == "ok", command

    def click(x, y):
        pointer_command(f"move {x} {y}")
        pointer_command("button 272 1")
        pointer_command("button 272 0")
        pointer_command("move 10 600")

    # Keep banner and history captures separate from the panel clock and dock.
    banners = "870,32 410x540"
    page = "415,85 450x470"
    history = "435,235 410x304"
    clear = (770, 203)

    def first_card():
        return wait(lambda: next(iter(cards(args, env, history, LIGHT_CARD)), None))

    def remove_first_item():
        x, y, width, _ = first_card()
        click(x + width - 19, y + 22)

    def remove_first_group():
        x, y, width, _ = first_card()
        click(x + width - 19, y - 18)

    def image_in_history(color):
        try:
            wait(lambda: shows_color(args, env, history, color))
        except TimeoutError:
            Path(args.report).with_name("history-image-failure.png").write_bytes(
                subprocess.check_output([args.grim, "-o", "HEADLESS-1", "-"], env=env, timeout=5))
            raise

    def press(key):
        subprocess.run([args.wtype, "-k", key], env=env, check=True, timeout=5)

    def signals(client, notification):
        dispatch()
        return [event for event in client.events if event[1][0] == notification
                and event[0] != "ActivationToken"]

    def toggle_dnd(expected):
        # History contains no duplicate preference: the native Settings switch uses
        # the same Shell1 key. Here test history and banner behaviour for both values.
        ctl("config", "set", "general.do_not_disturb=" + str(expected).lower())
        wait(lambda: settings()["do_not_disturb"] is expected)
        assert tomllib.loads(config_file.read_text())["general"]["do_not_disturb"] is expected

    try:
        pointer_command("move 10 600")
        time.sleep(.15)  # Allow GTK to bind the new virtual pointer and present the fixture.
        empty_banners = capture(banners)
        desktop = capture(page)
        open_history()
        empty_history = capture(history)

        transient = sender.notify("Transient message", hints={"transient": GLib.Variant("b", True)})
        wait(lambda: capture(banners) != empty_banners)
        sender.close(transient)
        closed(transient, 3)
        wait(lambda: capture(banners) == empty_banners)
        stays(history, empty_history, "a transient notification appeared in history")

        original = sender.notify("Original history entry")
        wait(lambda: capture(history) != empty_history)
        x, y, width, height = first_card()
        first_summary = f"{x + 6},{y + 24} {width - 49}x25"
        below_first_row = f"{x},{y + height + 5} {width}x46"
        original_summary = capture(first_summary)
        original_below = capture(below_first_row)
        assert sender.notify("Updated history entry", replaces=original) == original
        wait(lambda: capture(first_summary) != original_summary)
        assert capture(below_first_row) == original_below, "replacement added another history row"
        active = [original, *(sender.notify(f"Ordinary message {n}") for n in range(3))]
        wait(lambda: capture(banners) != empty_banners)
        toggle_dnd(True)
        for notification in active:
            closed(notification, 4)
        close_history()
        wait(lambda: capture(banners) == empty_banners)

        open_history()
        assert capture(history) != empty_history, "history vanished on reopening"
        click(*clear)
        wait(lambda: capture(history) == empty_history)
        suppressed = sender.notify("Suppressed message kept in history")
        closed(suppressed, 4)
        wait(lambda: capture(history) != empty_history)
        assert capture(banners) == empty_banners, "Do Not Disturb displayed a suppressed banner"
        preview = Path(args.report).with_name("preview-notification-history.png")
        preview.write_bytes(subprocess.check_output([args.grim, "-o", "HEADLESS-1", "-"],
                                                   env=env, timeout=5))

        click(*clear)
        wait(lambda: capture(history) == empty_history)
        sender.notify("Message from another application", app="Other fixture")
        wait(lambda: capture(history) != empty_history)
        other_history = capture(history)
        sender.notify("First message in group")
        wait(lambda: capture(history) != other_history)
        one_message = capture(history)
        latest = sender.notify("Second message in group",
                               hints={"urgency": GLib.Variant("y", 2)})
        wait(lambda: capture(history) != one_message)
        wait(lambda: capture(banners) != empty_banners)
        remove_first_item()
        wait(lambda: capture(history) == one_message)
        assert capture(banners) != empty_banners, "deleting history dismissed an active banner"
        sender.close(latest)
        closed(latest, 3)
        remove_first_group()
        wait(lambda: capture(history) == other_history)
        click(*clear)
        wait(lambda: capture(history) == empty_history)
        close_history()
        critical = sender.notify("Critical message", hints={"urgency": GLib.Variant("y", 2)})
        wait(lambda: capture(banners) != empty_banners)
        sender.close(critical)
        closed(critical, 3)
        wait(lambda: capture(banners) == empty_banners)
        expiring = sender.notify("Expiring critical message", timeout=350,
                                 hints={"urgency": GLib.Variant("y", 2)})
        closed(expiring, 1)

        open_history()
        toggle_dnd(False)
        close_history()
        stays(banners, empty_banners, "a suppressed banner returned after disabling DND")
        normal = sender.notify("New ordinary message after Do Not Disturb")
        wait(lambda: capture(banners) != empty_banners)
        sender.close(normal)
        closed(normal, 3)

        color = b"\xe7\x0f\x9b"
        image = sender.notify("Saved image", hints={"image_data": image_hint(color)})
        wait(lambda: shows_color(args, env, banners, color))
        sender.close(image)
        closed(image, 3)
        open_history()
        image_in_history(color)
        close_history()

        file_color = b"\x14\xd9\x8c"
        path = image_file(env, file_color)
        local = sender.notify("Saved local image", hints={"image_path": GLib.Variant("s", str(path))})
        wait(lambda: shows_color(args, env, banners, file_color))
        sender.close(local)
        closed(local, 3)
        path.unlink()
        open_history()
        image_in_history(file_color)
        close_history()

        open_history()
        click(*clear)
        wait(lambda: capture(history) == empty_history)
        close_history()

        default = sender.notify("Keyboard activation from history", actions=("default", "Open"))
        open_history()
        focused = False
        for _ in range(12):
            press("Tab")
            time.sleep(.08)
            if focus_on_content(args, env, first_card(), LIGHT_FOCUS):
                focused = True
                break
        assert focused, "history’s source link did not expose a visible keyboard focus"
        press("Return")
        closed(default, 2)
        assert signals(sender, default) == [
            ("ActionInvoked", (default, "default")), ("NotificationClosed", (default, 2)),
        ]
        wait(lambda: not dialog()["mapped"])

        # A closed ID must not be sent again, even if its client is still alive.
        closed_default = sender.notify("Closed default is informational", actions=("default", "Open"))
        sender.close(closed_default)
        closed(closed_default, 3)
        open_history()
        x, y, _, _ = first_card()
        click(x + 60, y + 53)
        assert dialog()["mapped"]
        assert signals(sender, closed_default) == [("NotificationClosed", (closed_default, 3))]
        close_history()

        source_name = "org.mosaic.NotificationFixture"
        source_path = "/org/mosaic/NotificationFixture"
        source_id = source_name + ".desktop"
        app_path = Path(env["XDG_DATA_HOME"]) / "applications" / source_id
        app_path.write_text("[Desktop Entry]\nType=Application\nName=Notification fixture\n"
                            "DBusActivatable=true\nExec=" + sys.executable + "\n")
        # A registered GApplication owns the sender connection and exposes the
        # actual org.freedesktop.Application.Activate implementation. No
        # hand-built Python GClosure or autostart of an external process.
        app = Gio.Application.new(source_name, Gio.ApplicationFlags.FLAGS_NONE)
        activates = []
        app.connect("activate", lambda _: activates.append("Activate"))
        assert app.register(None) and not app.get_is_remote()
        source = Client(env["DBUS_SESSION_BUS_ADDRESS"], app.get_dbus_connection())
        source.subscribe()

        spoof = sender.notify("Another sender cannot open the fixture",
                             hints={"desktop-entry": GLib.Variant("s", source_id)})
        sender.close(spoof)
        closed(spoof, 3)
        open_history()
        x, y, _, _ = first_card()
        click(x + 60, y + 53)
        until = time.monotonic() + 1.2
        while time.monotonic() < until:
            dispatch()
            time.sleep(.03)
        assert not activates and dialog()["mapped"]
        close_history()

        owned = source.notify("Known source from history",
                              hints={"desktop-entry": GLib.Variant("s", source_id)})
        source.close(owned)
        wait(lambda: signals(source, owned))
        open_history()
        x, y, _, _ = first_card()
        click(x + 60, y + 53)
        wait(lambda: dispatch() or activates)
        assert activates == ["Activate"]
        assert signals(source, owned) == [("NotificationClosed", (owned, 3))]
        wait(lambda: not dialog()["mapped"])
        app.quit()
    finally:
        if pointer.poll() is None:
            pointer.stdin.write("quit\n")
            pointer.stdin.flush()
            assert pointer.wait(timeout=3) == 0

    result = {"passed": True, "dnd_toggle_persisted": True, "active_and_queued_banners_closed": True,
              "ordinary_banners_suppressed": True, "critical_banners_bypass_dnd": True,
              "suppressed_banners_never_replay": True, "history_replacement": True,
              "transient_excluded_from_history": True, "history_cleared": True,
              "history_item_removed": True, "history_group_removed": True,
              "image_stays_in_history_after_banner_close": True,
              "file_preview_survives_source_removal": True,
              "history_default_from_keyboard_with_visible_focus": True,
              "closed_notification_not_replayed": True,
              "history_activates_only_original_verified_sender": True}
    Path(args.report).with_name("notification-history.json").write_text(json.dumps(result, indent=2) + "\n")
    print(json.dumps(result), flush=True)
