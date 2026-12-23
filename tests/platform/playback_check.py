"""Keep two distinct playback streams routed independently on virtual outputs."""

import json
from pathlib import Path
import subprocess
import tomllib

from audio_check import audio_choice, native_key, open_audio_page, select_audio_option
from native_device_actions import Actions


def run(args, env, children, ctl, wait):
    def status():
        return tomllib.loads(ctl("audio", "status").stdout)

    def stream(application):
        return next((s for s in status()["playback"] if s["application"] == application), None)

    def set_audio(action, target, value, *, ok=True):
        return ctl("audio", "set", str(status()["revision"]), action, str(target), str(value), ok=ok)

    ui = Actions(env, wait, args.wtype)
    wait(lambda: status()["available"])

    def start(application):
        with open("/dev/zero", "rb") as silence:
            client = subprocess.Popen(
                [args.pacat, "--playback", "--raw", "--device=mosaic_alpha",
                 f"--client-name={application}", "--stream-name=Test playback"],
                env=env, stdin=silence, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
            )
        children.append(client)
        wait(lambda: stream(application))
        return client

    game_name, music_name = "Mosaic Game", "Mosaic Music"
    game = start(game_name)
    music = start(music_name)
    game_id = stream(game_name)["index"]
    assert game_id != stream(music_name)["index"]
    assert stream(game_name)["output"] == stream(music_name)["output"] == "mosaic_alpha"
    title = game_name + " — Test playback"

    def control(en, ru):
        return f"{en} · {title}", f"{ru} — {title}"

    default_output = status()["default_sink"]
    open_audio_page(ctl, wait)
    ui.press(("Applications", "Приложения"), role=37)
    select_audio_option(ui, args, env, title, "End")
    wait(lambda: stream(game_name)["output"] == "mosaic_beta")
    wait(lambda: audio_choice(ui, title) == "Beta")
    assert stream(music_name)["output"] == "mosaic_alpha"
    assert status()["default_sink"] == default_output
    if args.grim:
        subprocess.run(
            [args.grim, "-o", "HEADLESS-1",
             str(Path(args.report).with_name("preview-playback.png"))],
            env=env, check=True, timeout=4,
        )

    old_music = stream(music_name)
    ui.value(control("Volume", "Громкость"), 0)
    wait(lambda: stream(game_name)["volume"] == 0)
    set_audio("stream-volume", game_id, 37)
    wait(lambda: stream(game_name)["volume"] == 37)
    native_key(ui, args, env, control("Mute", "Без звука"), 7, "space")
    wait(lambda: stream(game_name)["muted"])
    assert stream(music_name) == old_music

    # The audio server can also move the stream while the panel is open.
    subprocess.run(
        [args.pactl, "move-sink-input", str(game_id), "mosaic_alpha"],
        env=env, check=True, timeout=4,
    )
    wait(lambda: stream(game_name)["output"] == "mosaic_alpha")
    wait(lambda: audio_choice(ui, title) == "Alpha")
    game.terminate()
    game.wait(timeout=4)
    wait(lambda: stream(game_name) is None)
    removed = set_audio("stream-output", "mosaic_beta", game_id, ok=False)
    assert removed.returncode != 0 and "InvalidArgument" in removed.stderr
    assert stream(music_name) == old_music
    ctl("dialog", "close")
    music.terminate()
    music.wait(timeout=4)
    wait(lambda: not status()["playback"])

    result = {
        "passed": True, "gtk_routes_one_application": True,
        "other_application_unchanged": True, "independent_volume_and_mute": True,
        "external_route_observed": True, "closed_stream_rejected": True,
    }
    (Path(args.report).parent / "playback.json").write_text(
        json.dumps(result, indent=2) + "\n"
    )
    print(json.dumps(result), flush=True)
