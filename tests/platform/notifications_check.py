"""Exercise the notification protocol and banners in the private desktop fixture."""

import json
from pathlib import Path
import select
import struct
import subprocess
import time
import zlib

from gi.repository import Gio, GLib

from notice_geometry import DARK_CARD, cards


BUS = "org.freedesktop.DBus"
BUS_PATH = "/org/freedesktop/DBus"
SERVICE = "org.freedesktop.Notifications"
OBJECT = "/org/freedesktop/Notifications"


class Client:
    def __init__(self, address, connection=None):
        flags = (Gio.DBusConnectionFlags.AUTHENTICATION_CLIENT
                 | Gio.DBusConnectionFlags.MESSAGE_BUS_CONNECTION)
        self.connection = connection or Gio.DBusConnection.new_for_address_sync(address, flags, None, None)
        self.events = []

    def call(self, method, signature=None, values=(), *, service=SERVICE):
        path = BUS_PATH if service == BUS else OBJECT
        params = GLib.Variant(signature, values) if signature else None
        return self.connection.call_sync(service, path, service, method, params, None,
                                         Gio.DBusCallFlags.NO_AUTO_START, 2000, None).unpack()

    def subscribe(self):
        def append_event(connection, sender, path, interface, name, params):
            self.events.append((name, params.unpack()))

        self.connection.signal_subscribe(None, SERVICE, None, OBJECT, None,
                                         Gio.DBusSignalFlags.NONE, append_event)
        self.call("GetId", service=BUS)  # Ensure the daemon has installed the signal match.

    def notify(self, summary, *, app="Notification fixture", replaces=0, timeout=0, actions=(), hints=None):
        return self.call("Notify", "(susssasa{sv}i)",
                         (app, replaces, "", summary,
                          "Integration test message", list(actions), hints or {}, timeout))[0]

    def close(self, notification):
        assert self.call("CloseNotification", "(u)", (notification,)) == ()

    def rejected_close(self, notification, expected_error):
        try:
            self.close(notification)
        except GLib.Error as error:
            assert Gio.DBusError.get_remote_error(error) == f"{BUS}.Error.{expected_error}", error
        else:
            raise AssertionError(f"closing notification {notification} should return {expected_error}")


def dispatch():
    context = GLib.MainContext.default()
    while context.pending():
        context.iteration(False)


def image_hint(color, *, stride=72):
    return GLib.Variant("(iiibiiay)", (24, 20, stride, False, 8, 3, bytes(color) * 480))


def shows_color(args, env, geometry, color):
    pixels = subprocess.check_output(
        [args.grim, "-t", "ppm", "-g", geometry, "-"], env=env, timeout=5
    ).split(b"\n", 3)[-1]
    return sum(pixels[offset:offset + 3] == color for offset in range(0, len(pixels), 3)) >= 120


def image_file(env, color):
    def chunk(kind, payload):
        return (struct.pack(">I", len(payload)) + kind + payload
                + struct.pack(">I", zlib.crc32(kind + payload)))

    path = Path(env["XDG_RUNTIME_DIR"]) / "notification picture.png"
    pixels = (b"\x00" + color * 24) * 20
    header = struct.pack(">IIBBBBB", 24, 20, 8, 2, 0, 0, 0)
    path.write_bytes(b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", header)
                     + chunk(b"IDAT", zlib.compress(pixels)) + chunk(b"IEND", b""))
    return path


class NotificationCheck:
    def __init__(self, address, connection=None):
        self.existing = Client(address)
        self.sender = Client(address)
        self.observer = Client(address)
        # ALLOW_REPLACEMENT | DO_NOT_QUEUE also detects an unexpected REPLACE_EXISTING claim.
        assert self.existing.call("RequestName", "(su)", (SERVICE, 5), service=BUS) == (1,)

    def run(self, args, env, children, wait):
        sender, observer = self.sender, self.observer
        time.sleep(.15)  # Allow the shell's asynchronous initial name request to complete.
        assert sender.call("GetNameOwner", "(s)", (SERVICE,), service=BUS) == (
            self.existing.connection.get_unique_name(),
        ), "the shell replaced the existing notification service"
        assert self.existing.call("ReleaseName", "(s)", (SERVICE,), service=BUS) == (1,)

        def capabilities():
            try:
                return sender.call("GetCapabilities")[0]
            except GLib.Error as error:
                if Gio.DBusError.get_remote_error(error) not in {
                    f"{BUS}.Error.NameHasNoOwner", f"{BUS}.Error.ServiceUnknown",
                }:
                    raise
                return None

        try:
            assert set(wait(capabilities, seconds=4)) == {"body", "actions", "icon-static"}
        except TimeoutError as error:
            raise AssertionError("the shell did not export the notification service after name release") from error
        name, _, _, spec = sender.call("GetServerInformation")
        assert (name, spec) == ("VibeShell", "1.2")
        sender.subscribe()
        observer.subscribe()

        def saw(client, name, *values):
            dispatch()
            return (name, values) in client.events

        first = sender.notify("Original", timeout=1000)
        assert first > 0
        assert sender.notify("Replacement", replaces=first) == first
        foreign = observer.notify("Independent notification", replaces=first)
        assert foreign > 0 and foreign != first
        observer.rejected_close(first, "AccessDenied")
        expiring = sender.notify("Expiring", timeout=1200)
        wait(lambda: saw(sender, "NotificationClosed", expiring, 1))
        sender.rejected_close(expiring, "InvalidArgs")
        assert not saw(observer, "NotificationClosed", expiring, 1)
        assert not any(event[1][0] == first for event in sender.events), sender.events
        sender.close(first)
        wait(lambda: saw(sender, "NotificationClosed", first, 3))
        assert not saw(observer, "NotificationClosed", first, 3)
        observer.close(foreign)
        wait(lambda: saw(observer, "NotificationClosed", foreign, 3))
        assert not saw(sender, "NotificationClosed", foreign, 3)

        banner_check(args, env, children, wait, sender, observer, saw)
        result = {"passed": True, "existing_service_preserved": True,
                  "service_available_after_release": True, "sender_owned_replacement_and_close": True,
                  "expiration_and_client_close_signals": True, "unicast_signals": True,
                  "three_visible_banners": True, "queued_banner_promoted": True,
                  "action_from_banner": True, "default_from_banner_content": True,
                  "banner_close_does_not_invoke_default": True, "narrow_banner_fits": True, "image_banner_and_replacement": True,
                  "file_image_and_inline_precedence": True}
        Path(args.report).with_name("notifications.json").write_text(json.dumps(result, indent=2) + "\n")
        print(json.dumps(result), flush=True)


def banner_check(args, env, children, wait, sender, observer, saw):
    def capture(*selection):
        return subprocess.check_output([args.grim, *selection, "-"],
                                       env=env, timeout=5)

    banner_region = ("-g", "870,32 410x540")
    time.sleep(.15)  # Let the compositor present the empty stack after the last close.
    baseline = capture(*banner_region)

    def changed(previous):
        return wait(lambda: image if (image := capture(*banner_region)) != previous else None)

    stack = []
    frame = baseline
    for label in ("First", "Second", "Third"):
        stack.append(sender.notify(label))
        frame = changed(frame)
    stack.append(sender.notify("Queued"))
    time.sleep(.15)
    assert capture(*banner_region) == frame, "the queued card changed the three-card stack"
    sender.close(stack.pop(0))
    promoted = changed(frame)
    assert promoted != baseline
    for notification in stack:
        sender.close(notification)
    wait(lambda: capture(*banner_region) == baseline)

    notification = sender.notify("Application notification", actions=("open", "Open"))
    changed(baseline)
    preview = Path(args.report).with_name("preview-notifications.png")
    preview.write_bytes(capture("-o", "HEADLESS-1"))

    pointer = subprocess.Popen([args.pointer, "1280", "720"], env=env, stdin=subprocess.PIPE,
                               stdout=subprocess.PIPE, text=True, bufsize=1)
    children.append(pointer)

    def pointer_command(command):
        pointer.stdin.write(command + "\n")
        pointer.stdin.flush()
        assert select.select([pointer.stdout], [], [], 3)[0], command
        assert pointer.stdout.readline().strip() == "ok", command

    def shown_card():
        return wait(lambda: next(iter(cards(args, env, banner_region[1], DARK_CARD)), None))

    def click(x, y):
        pointer_command(f"move {x} {y}")
        time.sleep(.15)
        pointer_command("button 272 1")
        pointer_command("button 272 0")
        pointer_command("move 10 600")

    def events_for(notification):
        return [event for event in sender.events if event[1][0] == notification
                and event[0] != "ActivationToken"]

    try:
        x, y, width, height = shown_card()
        click(x + 60, y + height - 19)
        wait(lambda: saw(sender, "NotificationClosed", notification, 2))
        assert events_for(notification) == [
            ("ActionInvoked", (notification, "open")),
            ("NotificationClosed", (notification, 2)),
        ], sender.events
        assert not saw(observer, "ActionInvoked", notification, "open")
        assert not saw(observer, "NotificationClosed", notification, 2)
        wait(lambda: capture(*banner_region) == baseline)

        both = ("default", "Open the source", "reply", "Reply")
        default = sender.notify("Content opens its source", actions=both)
        x, y, _, _ = shown_card()
        click(x + 75, y + 53)
        wait(lambda: saw(sender, "NotificationClosed", default, 2))
        assert events_for(default) == [
            ("ActionInvoked", (default, "default")),
            ("NotificationClosed", (default, 2)),
        ], sender.events
        assert not saw(observer, "ActionInvoked", default, "default")
        wait(lambda: capture(*banner_region) == baseline)

        explicit = sender.notify("An explicit action is separate", actions=both)
        x, y, _, height = shown_card()
        click(x + 60, y + height - 19)
        wait(lambda: saw(sender, "NotificationClosed", explicit, 2))
        assert events_for(explicit) == [
            ("ActionInvoked", (explicit, "reply")),
            ("NotificationClosed", (explicit, 2)),
        ]

        dismiss = sender.notify("Close does not open the source", actions=both)
        x, y, width, _ = shown_card()
        click(x + width - 18, y + 23)
        wait(lambda: saw(sender, "NotificationClosed", dismiss, 2))
        assert events_for(dismiss) == [("NotificationClosed", (dismiss, 2))]
        wait(lambda: capture(*banner_region) == baseline)
    finally:
        pointer.stdin.write("quit\n")
        pointer.stdin.flush()
        assert pointer.wait(timeout=3) == 0

    color = b"\xe7\x0f\x9b"
    region = banner_region[1]
    notification = sender.notify("Image", hints={"image-data": image_hint(color)})
    wait(lambda: shows_color(args, env, region, color))
    assert sender.notify(
        "Malformed image", replaces=notification, hints={"image-data": image_hint(color, stride=2)}
    ) == notification
    wait(lambda: not shows_color(args, env, region, color))
    assert capture(*banner_region) != baseline, "invalid image removed the notification"
    sender.close(notification)
    wait(lambda: capture(*banner_region) == baseline)

    file_color = b"\x14\xd9\x8c"
    path = image_file(env, file_color)
    file_hint = {"image-path": GLib.Variant("s", path.as_uri())}
    notification = sender.notify("Local image", hints=file_hint)
    wait(lambda: shows_color(args, env, region, file_color))
    assert sender.notify(
        "Pixels take precedence", replaces=notification,
        hints={**file_hint, "image-data": image_hint(color)},
    ) == notification
    wait(lambda: shows_color(args, env, region, color))
    assert not shows_color(args, env, region, file_color)
    sender.close(notification)
    subprocess.run(
        [args.randr, "--output", "HEADLESS-1", "--custom-mode", "320x480@60Hz"],
        env=env, check=True, capture_output=True, timeout=5,
    )
    narrow = sender.notify("Длинный заголовок " * 7, actions=("default", "Открыть"))
    x, y, width, height = wait(lambda: next(iter(cards(
        args, env, "0,32 320x410", DARK_CARD)), None))
    assert 4 <= x < 36 and x + width <= 316 and y + height <= 442, (x, y, width, height)
    sender.close(narrow)
    subprocess.run([args.randr, "--output", "HEADLESS-1", "--custom-mode", "1280x720@60Hz"],
                   env=env, check=True, timeout=5)

    wait(lambda: capture(*banner_region) == baseline)
