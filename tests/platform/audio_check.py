"""Test native Settings sound controls against a private PulseAudio server."""

import json
from pathlib import Path
import subprocess
import tomllib

from gi.repository import GLib
from native_device_actions import Actions, ACC, CMP, PROP, VAL

OUTPUT_VOLUME = ("Output volume", "Громкость выхода")


def start(args, env, root, children, logs, wait):
    socket = root / "pulse-native"
    env["PULSE_SERVER"] = f"unix:{socket}"
    env["PULSE_STATE_PATH"] = str(root / "pulse-state")
    env["PULSE_COOKIE"] = str(root / "pulse-cookie")
    log = (root / f"pulse-{len(children)}.log").open("w+")
    logs.append(log)
    server = subprocess.Popen(
        [
            args.pulseaudio, "-n", "--daemonize=no", "--exit-idle-time=-1",
            "--use-pid-file=no", "--log-target=stderr",
            "-L", f"module-native-protocol-unix socket={socket} auth-anonymous=1",
            "-L", "module-null-sink sink_name=mosaic_alpha sink_properties=device.description=Alpha",
            "-L", "module-null-sink sink_name=mosaic_beta sink_properties=device.description=Beta",
            "-L", "module-remap-source master=mosaic_alpha.monitor source_name=mosaic_mic",
        ],
        env=env, stdout=log, stderr=log,
    )
    children.append(server)
    wait(lambda: subprocess.run(
        [args.pactl, "info"], env=env, capture_output=True, timeout=3
    ).returncode == 0)
    return server


def open_audio_page(ctl, wait):
    ctl("settings", "audio-editor")
    wait(lambda: tomllib.loads(ctl("dialog", "state").stdout)["kind"] == "audio")


def current_value(ui, names):
    target = ui.find(names, VAL)
    return (ui.call(*target, PROP, "Get", GLib.Variant("(ss)", (VAL, "CurrentValue")))
            if target else None)


def native_key(ui, args, env, names, role, *keys):
    ui.focus(names, role=role)
    command = [args.wtype, "-s", "80"]
    for key in keys:
        command.extend(["-k", key, "-s", "70"])
    subprocess.run(command, env=env, check=True, timeout=5)


def audio_combo(ui, row_caption):
    # GTK exposes the DropDown under its selected value rather than the caption.
    # Start at the correct hardware or application row, never at a global "Beta".
    target = ui.find(row_caption, CMP, role=29)  # LABEL
    if not target:
        return None
    bus, label = target
    _, parent = ui.call(bus, label, PROP, "Get", GLib.Variant("(ss)", (ACC, "Parent")))
    for _, child in ui.call(bus, parent, ACC, "GetChildren"):
        if ui.call(bus, child, ACC, "GetRole") == 11:  # COMBO_BOX
            for _, button in ui.call(bus, child, ACC, "GetChildren"):
                if ui.call(bus, button, ACC, "GetRole") == 62:  # TOGGLE_BUTTON
                    return bus, child, button
    return None


def audio_choice(ui, row_caption):
    target = audio_combo(ui, row_caption)
    if target:
        bus, combo, _ = target
        return ui.call(bus, combo, PROP, "Get", GLib.Variant("(ss)", (ACC, "Name")))
    return None


def select_audio_option(ui, args, env, caption, key):
    bus, combo, button = ui.wait(lambda: audio_combo(ui, caption))
    # GTK's Wayland AT-SPI bridge does not always implement GrabFocus. The
    # combo and inner toggle can report focus differently. Verify it before
    # sending any key that could commit a change.
    for _ in range(100):
        if any(ui.call(bus, p, ACC, "GetState")[0] & (1 << 12) for p in (combo, button)):
            break
        subprocess.run([args.wtype, "-s", "40", "-k", "Tab"], env=env, check=True, timeout=4)
    else:
        raise AssertionError(f"Native keyboard focus never reached {caption}")
    subprocess.run([args.wtype, "-s", "100", "-k", "space", "-s", "160", "-k", key,
                    "-s", "100", "-k", "Return"], env=env, check=True, timeout=5)


def run(args, env, root, children, logs, ctl, wait, server):
    def status():
        return tomllib.loads(ctl("audio", "status").stdout)

    def pactl(*cmd):
        return subprocess.check_output([args.pactl, *cmd], env=env, text=True, timeout=3).strip()

    def apply(action, name, value):
        ctl("audio", "set", str(status()["revision"]), action, name, str(value))

    def device(group, name):
        return next(d for d in status()[group] if d["name"] == name)

    ui = Actions(env, wait, args.wtype)

    wait(lambda: status()["available"])
    apply("default-sink", "mosaic_beta", 0)
    wait(lambda: status()["default_sink"] == "mosaic_beta")
    apply("default-source", "mosaic_mic", 0)
    wait(lambda: status()["default_source"] == "mosaic_mic")
    assert pactl("get-default-sink") == "mosaic_beta"
    assert pactl("get-default-source") == "mosaic_mic"

    pactl("set-sink-volume", "mosaic_beta", "50%", "100%")
    wait(lambda: device("sinks", "mosaic_beta")["channels"] == [32768, 65536])
    apply("sink-volume", "mosaic_beta", 44)
    wait(lambda: device("sinks", "mosaic_beta")["volume"] == 44)
    channels = device("sinks", "mosaic_beta")["channels"]
    assert abs(channels[0] * 2 - channels[1]) <= 1
    assert "44%" in pactl("get-sink-volume", "mosaic_beta")
    apply("source-mute", "mosaic_mic", 1)
    assert pactl("get-source-mute", "mosaic_mic") == "Mute: yes"
    apply("source-volume", "mosaic_mic", 32)
    assert "32%" in pactl("get-source-volume", "mosaic_mic")
    assert device("sources", "mosaic_mic")["muted"]
    pactl("set-source-volume", "mosaic_mic", "55%")
    wait(lambda: device("sources", "mosaic_mic")["volume"] == 55)

    apply("sink-balance", "mosaic_beta", 125)
    adjusted = device("sinks", "mosaic_beta")
    assert adjusted["balance"] == 125
    assert adjusted["channels"][1] == max(channels)
    assert abs(adjusted["channels"][0] * 4 - adjusted["channels"][1] * 3) <= 2

    before = status()["revision"]
    pactl("set-sink-volume", "mosaic_beta", "71%")
    stale = ctl("audio", "set", str(before), "sink-volume", "mosaic_beta", "36", ok=False)
    assert stale.returncode and "Conflict" in stale.stderr
    wait(lambda: device("sinks", "mosaic_beta")["volume"] == 71)
    assert "71%" in pactl("get-sink-volume", "mosaic_beta")
    assert ctl("audio", "set", str(status()["revision"]), "sink-volume",
               "mosaic_beta", "101", ok=False).returncode

    ctl("control-center")
    wait(lambda: tomllib.loads(ctl("dialog", "state").stdout)["kind"] == "control-center")
    ui.press(("Sound", "Звук"), role=43)  # Native quick action opens the one audio editor.
    wait(lambda: current_value(ui, OUTPUT_VOLUME) == 71)
    ui.value(OUTPUT_VOLUME, 0)
    wait(lambda: device("sinks", "mosaic_beta")["volume"] == 0)
    if args.grim:
        subprocess.run(
            [args.grim, "-o", "HEADLESS-1", str(Path(args.report).with_name("preview-audio.png"))],
            env=env, check=True, timeout=5,
        )
    pactl("set-sink-volume", "mosaic_beta", "29%")
    wait(lambda: device("sinks", "mosaic_beta")["volume"] == 29)
    wait(lambda: current_value(ui, OUTPUT_VOLUME) == 29)

    pactl("set-sink-mute", "mosaic_beta", "0")
    wait(lambda: not device("sinks", "mosaic_beta")["muted"])
    native_key(ui, args, env, ("Mute output", "Отключить звук"), 7, "space")
    wait(lambda: device("sinks", "mosaic_beta")["muted"])
    assert pactl("get-sink-mute", "mosaic_beta") == "Mute: yes"

    before_balance = max(device("sinks", "mosaic_beta")["channels"])
    ui.value(("Output balance", "Баланс выхода"), 0)
    wait(lambda: device("sinks", "mosaic_beta")["balance"] == 0)
    assert device("sinks", "mosaic_beta")["channels"] == [before_balance, 0]
    assert pactl("get-default-sink") == "mosaic_beta"

    ui.value(("Input level", "Уровень входа"), 0)
    wait(lambda: device("sources", "mosaic_mic")["volume"] == 0)
    assert device("sources", "mosaic_mic")["muted"]
    if args.grim:
        subprocess.run(
            [args.grim, "-o", "HEADLESS-1", str(Path(args.report).with_name("preview-levels.png"))],
            env=env, check=True, timeout=5,
        )

    mono = pactl("load-module", "module-null-sink", "sink_name=mosaic_mono",
                 "channels=1", "channel_map=mono")
    wait(lambda: any(entry["name"] == "mosaic_mono" for entry in status()["sinks"]))
    assert "balance" not in device("sinks", "mosaic_mono")
    refused = ctl("audio", "set", str(status()["revision"]), "sink-balance",
                  "mosaic_mono", "50", ok=False)
    assert refused.returncode and "InvalidArgument" in refused.stderr
    pactl("unload-module", mono)

    server.terminate()
    server.wait(timeout=4)
    wait(lambda: not status()["available"])
    wait(lambda: ui.has(("Audio server unavailable", "Аудиосервер недоступен")))
    assert tomllib.loads(ctl("dialog", "state").stdout)["mapped"]
    assert ctl("audio", "set", str(status()["revision"]), "sink-volume",
               "mosaic_beta", "25", ok=False).returncode
    start(args, env, root, children, logs, wait)
    wait(lambda: status()["available"])
    assert len(status()["sinks"]) == 2
    assert tomllib.loads(ctl("dialog", "state").stdout)["mapped"]
    wait(lambda: ui.has(OUTPUT_VOLUME, iface=VAL))
    ctl("dialog", "close")
    wait(lambda: not tomllib.loads(ctl("dialog", "state").stdout)["mapped"])

    result = {
        "passed": True, "default_devices": True, "volume_preserves_balance": True,
        "input_mute": True, "native_control_center_sound_route": True,
        "gtk_output_volume": True, "gtk_output_mute": True,
        "external_volume": True,
        "conflict_refused": True, "server_restart_recovered": True,
        "gtk_stereo_balance": True, "gtk_input_level": True,
        "balance_preserves_peak": True, "mic_level_preserves_mute": True,
        "mono_balance_refused": True,
    }
    (Path(args.report).parent / "audio.json").write_text(json.dumps(result, indent=2) + "\n")
    print(json.dumps(result), flush=True)
