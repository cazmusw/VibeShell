"""Exercise hardware profile and port selections with an isolated pactl fixture."""

import json
from pathlib import Path
import subprocess
import tomllib

import hardware_pactl as model
from audio_check import audio_choice, open_audio_page, select_audio_option
from native_device_actions import Actions


def run(args, env, path, children, ctl, wait):
    def status():
        return tomllib.loads(ctl("audio", "status").stdout)

    def command(action, name, index, *, revision=None, ok=True):
        revision = status()["revision"] if revision is None else revision
        return ctl("audio", "set", str(revision), action, name, str(index), ok=ok)

    def index(options, name):
        return next(i for i, option in enumerate(options) if option["name"] == name)

    ui = Actions(env, wait, args.wtype)

    def close():
        ctl("dialog", "close")
        wait(lambda: not tomllib.loads(ctl("dialog", "state").stdout)["mapped"])

    wait(lambda: status()["cards"])
    card = status()["cards"][0]
    unavailable = command("card-profile", model.card_name,
                          index(card["profiles"], "output:hdmi-stereo"), ok=False)
    assert unavailable.returncode and "InvalidArgument" in unavailable.stderr

    open_audio_page(ctl, wait)
    ui.press(("Profiles and ports", "Профили и порты"), role=37)
    select_audio_option(ui, args, env, ("Profile · Test audio card", "Профиль · Test audio card"), "End")
    wait(lambda: status()["cards"][0]["active_profile"] == model.output_only)
    assert not status()["sources"]
    assert model.get_state(path)["profile"] == model.output_only

    select_audio_option(ui, args, env, ("Output port · Test output", "Порт выхода · Test output"), "Home")
    wait(lambda: status()["sinks"][0]["active_port"] == model.headphones)
    assert model.get_state(path)["sink_port"] == model.headphones
    command("card-profile", model.card_name, index(card["profiles"], model.duplex))
    wait(lambda: status()["sources"])
    source = status()["sources"][0]
    command("source-port", model.microphone_name, index(source["ports"], model.external_mic))
    wait(lambda: status()["sources"][0]["active_port"] == model.external_mic)
    assert model.get_state(path)["source_port"] == model.external_mic
    wait(lambda: audio_choice(ui, ("Input port · Test input", "Порт входа · Test input")) == "External mic")

    if args.grim:
        subprocess.run(
            [args.grim, "-o", "HEADLESS-1",
             str(Path(args.report).with_name("preview-hardware.png"))],
            env=env, check=True, timeout=4,
        )
    stale = status()["revision"]
    output = status()["sinks"][0]
    state = model.get_state(path)
    state["headphones_available"] = False
    state["sink_port"] = model.speakers
    model.store(path, state)
    wait(lambda: status()["sinks"][0]["active_port"] == model.speakers)
    wait(lambda: audio_choice(ui, ("Output port · Test output", "Порт выхода · Test output")) == "Speakers")
    refused = command("sink-port", model.speaker_name,
                      index(output["ports"], model.headphones), revision=stale, ok=False)
    assert refused.returncode and "Conflict" in refused.stderr
    close()
    result = {
        "passed": True, "gtk_card_profile": True, "gtk_output_port": True,
        "source_port": True, "profile_updates_devices": True,
        "unavailable_profile_refused": True, "external_port_change_observed": True,
        "stale_port_refused": True,
    }
    (Path(args.report).parent / "hardware.json").write_text(json.dumps(result, indent=2) + "\n")
    print(json.dumps(result), flush=True)
