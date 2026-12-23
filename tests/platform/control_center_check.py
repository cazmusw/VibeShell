"""Exercise appearance, panel shortcuts, and media controls in a private Labwc session."""

import json
from pathlib import Path
import re
import select
import signal
import subprocess
import sys
import time
import tomllib


def run(args, env, processes, ctl, wait, config_file):
    def dialog():
        return tomllib.loads(ctl("dialog", "state").stdout)

    def settings_window():
        for line in ctl("windows").stdout.splitlines():
            row = line.split("\t")
            if len(row) == 5 and row[2] == '"org.mosaic.Settings"' and row[4] == "false":
                return row[:2]
        return None

    def close_settings():
        key = settings_window()
        assert key, "expected the standalone Mosaic Settings window"
        ctl("window", "close", *key)
        wait(lambda: not settings_window())

    def showing(kind):
        if kind == "settings":
            return bool(settings_window())
        info = dialog()
        return info["mapped"] and info["kind"] == kind and info["connector"] == "HEADLESS-1"

    def settings():
        return tomllib.loads(ctl("config", "get").stdout)

    def keys(*names):
        command = [args.wtype, "-s", "100"]
        for name in names:
            command.extend(["-k", name])
        subprocess.run(command, env=env, check=True, timeout=5)

    ctl("control-center", "HEADLESS-1")
    wait(lambda: showing("control-center"))
    ctl("control-center", "HEADLESS-1")
    wait(lambda: not dialog()["mapped"])

    pointer = subprocess.Popen(
        [args.pointer, "1280", "720"], env=env,
        stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True,
    )
    processes.append(pointer)

    def send(command):
        pointer.stdin.write(command + "\n")
        pointer.stdin.flush()
        assert select.select([pointer.stdout], [], [], 3)[0]
        assert pointer.stdout.readline().strip() == "ok"

    def click(x, y):
        send(f"move {x} {y}")
        send("button 272 1")
        send("button 272 0")

    def region(geometry):
        return subprocess.check_output(
            [args.grim, "-g", geometry, "-"], env=env, timeout=5,
        )

    if args.grim:
        center = region("560,500 40x40")
        below_trigger = region("1090,52 40x40")

    send("move 1152 16")
    time.sleep(.15)  # Let GTK bind the new virtual pointer.
    send("button 272 1")
    send("button 272 0")
    wait(lambda: showing("control-center"))
    if args.grim:
        wait(lambda: region("1090,52 40x40") != below_trigger)
        assert region("560,500 40x40") == center, "Quick settings should open beneath the panel trigger"
        subprocess.run(
            [args.grim, "-o", "HEADLESS-1", str(Path(args.report).with_name("preview-center.png"))],
            env=env, check=True, timeout=5,
        )
    click(1180, 60)
    wait(lambda: settings()["general"]["do_not_disturb"])
    click(1180, 60)
    wait(lambda: not settings()["general"]["do_not_disturb"])
    click(580, 320)
    wait(lambda: not dialog()["mapped"])
    ctl("control-center", "HEADLESS-1")
    wait(lambda: showing("control-center"))

    ctl("config", "set", "theme.mode='dark'\ngeneral.reduced_motion=true")
    keys("Return", "End", "Return")
    wait(lambda: settings()["theme"]["mode"] == "system")
    keys("Tab", "Return", "End", "Return")
    wait(lambda: settings()["theme"]["symbolic_icon_weight"] == "bold")
    keys("Tab", "space")
    wait(lambda: not settings()["general"]["reduced_motion"])
    saved = tomllib.loads(config_file.read_text())
    assert saved["theme"]["mode"] == "system"
    assert saved["theme"]["symbolic_icon_weight"] == "bold"
    assert saved["general"]["reduced_motion"] is False

    original = config_file.read_text()
    new_revision = saved["revision"] + 1
    external, count = re.subn(r"(?m)^revision = \d+$", f"revision = {new_revision}", original)
    assert count == 1
    config_file.write_text(external)
    keys("space")
    assert config_file.read_text() == external
    assert settings() == saved
    ctl("reload")
    keys("space")
    wait(lambda: settings()["general"]["reduced_motion"])
    saved = tomllib.loads(config_file.read_text())

    keys("Tab", "Return")
    wait(lambda: showing("notifications"))
    keys("Escape")
    wait(lambda: not dialog()["mapped"])
    ctl("control-center")
    wait(lambda: showing("control-center"))
    keys("Tab", "Tab", "Tab", "Tab", "Return")
    wait(lambda: showing("settings"))
    close_settings()

    managed = config_file.with_name("managed.toml")
    config_file.rename(managed)
    config_file.symlink_to(managed)
    ctl("reload")
    try:
        ctl("control-center")
        wait(lambda: showing("control-center"))
        keys("Return")
        wait(lambda: showing("settings"))
        assert tomllib.loads(managed.read_text()) == saved
        close_settings()
    finally:
        config_file.unlink()
        managed.rename(config_file)
        ctl("reload")

    original_panel = settings()["panel"]

    def set_panel(order, hidden):
        ctl("config", "set", f"panel.order={json.dumps(order)}\npanel.hidden={json.dumps(hidden)}")
        assert settings()["panel"] == {**original_panel, "order": order, "hidden": hidden}

    def open_first(kind, screenshot=None):
        time.sleep(.22)
        if args.grim:
            below_icon = region("34,46 82x28")
            middle = region("620,340 40x40")
        click(16, 16)
        try:
            wait(lambda: showing(kind))
        except TimeoutError as error:
            raise AssertionError(f"Expected {kind} from first panel item, got {dialog()}") from error
        if kind in ("wifi", "bluetooth", "power", "audio", "temperatures") and args.grim:
            wait(lambda: region("34,46 82x28") != below_icon)
            assert region("620,340 40x40") == middle, "Indicator menu should stay below its button"
            screenshot = f"preview-{kind}-menu.png"
        if screenshot and args.grim:
            subprocess.run(
                [args.grim, "-o", "HEADLESS-1", str(Path(args.report).with_name(screenshot))],
                env=env, check=True, timeout=5,
            )
        if kind == "settings":
            close_settings()
        else:
            keys("Escape")
            wait(lambda: not dialog()["mapped"])

    shortcuts = {
        "wifi": "wifi",
        "bluetooth": "bluetooth",
        "brightness": "brightness",
        "audio": "audio",
        "power": "power",
        "temperatures": "temperatures",
        "media": "media",
        "appearance": "settings",
        "dock": "settings",
    }
    base_order = original_panel["order"]
    base_hidden = original_panel["hidden"]
    open_first("launcher")
    for item, kind in shortcuts.items():
        set_panel([item, *base_order], base_hidden)
        open_first(kind)
    set_panel(["dock", *base_order, *[item for item in shortcuts if item != "dock"]], base_hidden)
    open_first("settings", "preview-panel-shortcuts.png")
    set_panel(["wifi", "audio", *base_order], base_hidden)
    open_first("wifi")
    set_panel(["audio", "wifi", *base_order], base_hidden)
    open_first("audio")
    set_panel(["audio", "wifi", *base_order], ["audio", *base_hidden])
    open_first("wifi")

    def media_image(geometry):
        return subprocess.check_output(
            [args.grim, "-g", geometry, "-"], env=env, timeout=5,
        )

    def start_player(name, identity):
        events_path = config_file.with_name(f"{name}-mpris-events")
        fixture = Path(__file__).with_name("mpris_player.py")
        player = subprocess.Popen(
            [sys.executable, str(fixture), name, identity, str(events_path)], env=env,
        )
        processes.append(player)

        def events():
            assert player.poll() is None, f"MPRIS fixture {identity} exited"
            return events_path.read_text().splitlines() if events_path.exists() else []

        wait(lambda: events() == ["ready"])
        return player, events

    def expect_methods(events, *methods):
        expected = ["ready", *methods]
        wait(lambda: len(events()) >= len(expected))
        assert events() == expected

    set_panel(["media", *base_order], base_hidden)
    time.sleep(.22)  # Let the panel reflow before clicking the first item.
    track_area = "516,290 318x40"
    picker_name = "443,229 155x18"
    if args.grim:
        before_opening = media_image(track_area)
    click(16, 16)
    wait(lambda: showing("media"))
    if args.grim:
        wait(lambda: media_image(track_area) != before_opening)
        empty = media_image(track_area)

    alpha, alpha_events = start_player("mosaic_alpha", "Alpha Fixture")
    if args.grim:
        wait(lambda: media_image(track_area) != empty)
        original_track = media_image(track_area)
        alpha.send_signal(signal.SIGUSR1)
        wait(lambda: media_image(track_area) != original_track)
        alpha.send_signal(signal.SIGUSR1)
        wait(lambda: media_image(track_area) == original_track)
        subprocess.run(
            [args.grim, "-o", "HEADLESS-1", str(Path(args.report).with_name("preview-media.png"))],
            env=env, check=True, timeout=5,
        )

    beta, beta_events = start_player("mosaic_beta", "Beta Fixture")
    if args.grim:
        # A closed chooser keeps the same name when another player arrives.
        popup_area = "448,260 360x24"
        closed_picker = media_image(popup_area)

        def chooser_open():
            click(640, 239)
            time.sleep(.12)
            return media_image(popup_area) != closed_picker

        wait(chooser_open)
    else:
        time.sleep(.4)
        click(640, 239)
    keys("End", "Return")
    if args.grim:
        beta_name = media_image(picker_name)
    play_icon = "632,373 16x16"
    send("move 640 381")
    time.sleep(.15)
    if args.grim:
        stopped_icon = media_image(play_icon)
    click(640, 381)  # Play/Pause for the selected player.
    expect_methods(beta_events, "Play")
    # The same control must now send Pause after receiving PlaybackStatus.
    if args.grim:
        wait(lambda: media_image(play_icon) != stopped_icon)
    time.sleep(.25)  # Let the in-flight command and property refresh settle.
    if args.grim:
        subprocess.run(
            [args.grim, "-o", "HEADLESS-1", str(Path(args.report).with_name("preview-media-playing.png"))],
            env=env, check=True, timeout=5,
        )
    click(640, 381)
    expect_methods(beta_events, "Play", "Pause")
    time.sleep(.25)
    click(692, 381)
    expect_methods(beta_events, "Play", "Pause", "Next")
    time.sleep(.25)
    click(588, 381)
    expect_methods(beta_events, "Play", "Pause", "Next", "Previous")
    assert alpha_events() == ["ready"]

    beta.terminate()
    beta.wait(timeout=5)
    if args.grim:
        wait(lambda: media_image(picker_name) != beta_name)
    else:
        time.sleep(.25)
    click(640, 381)
    expect_methods(alpha_events, "Play")
    alpha.terminate()
    alpha.wait(timeout=5)
    if args.grim:
        wait(lambda: media_image(track_area) == empty)
    assert showing("media")
    click(447, 179)  # Back.
    wait(lambda: showing("control-center"))
    subprocess.run(
        [args.wtype, "-s", "100", "-M", "shift", "-k", "Tab", "-m", "shift", "-k", "Return"],
        env=env, check=True, timeout=5,
    )  # The Media tile precedes the initially focused theme control.
    wait(lambda: showing("media"))
    keys("Escape")
    wait(lambda: not dialog()["mapped"])

    # In the compact player the last two controls before Theme are Play and Next.
    player, events = start_player("mosaic_compact", "Compact Fixture")
    ctl("control-center")
    wait(lambda: showing("control-center"))
    time.sleep(.4)
    if args.grim:
        subprocess.run(
            [args.grim, "-o", "HEADLESS-1", str(Path(args.report).with_name("preview-compact.png"))],
            env=env, check=True, timeout=5,
        )

    subprocess.run(
        [args.wtype, "-s", "100", "-M", "shift", "-k", "Tab", "-k", "Tab",
         "-m", "shift", "-k", "Return"],
        env=env, check=True, timeout=5,
    )
    expect_methods(events, "Play")
    time.sleep(.25)
    keys("Tab", "Return")
    expect_methods(events, "Play", "Next")
    assert showing("control-center")
    keys("Escape")
    wait(lambda: not dialog()["mapped"])
    player.terminate()
    player.wait(timeout=5)

    set_panel(base_order, base_hidden)
    open_first("launcher")

    pointer.stdin.write("quit\n")
    pointer.stdin.flush()
    assert pointer.wait(timeout=3) == 0

    result = {
        "passed": True, "compact_transport": True, "focus_toggle": True, "panel_button_opens": True, "repeat_toggles": True,
        "outside_click_closes": True, "anchored_below_trigger": bool(args.grim),
        "keyboard_settings_persist": True, "keyboard_notifications_entry": True,
        "external_config_sync": True,
        "stale_write_rolled_back": True,
        "managed_config_keeps_shortcut": True, "escape_closes": True,
        "individual_panel_shortcuts_open": True, "panel_shortcuts_reorder_hide_and_restore": True,
        "mpris_transport_reaches_selected_player": True, "media_returns_to_control_center": True,
        "mpris_metadata_updates_visible": bool(args.grim),
        "mpris_empty_state_recovers": bool(args.grim),
    }
    (Path(args.report).parent / "control-center.json").write_text(
        json.dumps(result, indent=2) + "\n"
    )
    print(json.dumps(result), flush=True)
