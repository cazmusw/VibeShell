"""Exercise the Dock context menu on the private headless seat."""

import json
from pathlib import Path
import select
import subprocess
import tomllib

from dock_behavior import first_bottom_icon


def run(args, env, children, logs, ctl, wait, windows, force=True):
    report = Path(args.report).with_name("dock-close.json")
    app_id = '"mosaic-stage-0-probe"'
    other_id = '"mosaic-dock-close-other"'

    def keys(identifier):
        return {tuple(window[:2]) for window in windows() if window[2] == identifier}

    def fixture(mode, identifier=app_id):
        previous = keys(identifier)
        log = report.with_name(f"{mode[2:]}.log").open("w+")
        logs.append(log)
        process = subprocess.Popen([args.probe, mode], env=env, stdout=log, stderr=log)
        children.append(process)
        key, = wait(lambda: keys(identifier) - previous)
        return process, key, Path(log.name)

    ctl("config", "set", "pins=['mosaic-stage-0-probe.desktop']\n"
        "dock.auto_hide=false\ndock.edge='bottom'\ndock.icon_size=48\n"
        "dock.magnification=false\ndock.hover.cards_enabled=false")
    output = tomllib.loads(ctl("outputs").stdout)["outputs"][0]
    width, height = output["width"], output["height"]
    pointer = subprocess.Popen([args.pointer, str(width), str(height)], env=env, text=True,
                               stdin=subprocess.PIPE, stdout=subprocess.PIPE)
    children.append(pointer)

    def send(command):
        pointer.stdin.write(command + "\n")
        pointer.stdin.flush()
        assert select.select([pointer.stdout], [], [], 3)[0], "virtual pointer timed out"
        assert pointer.stdout.readline().strip() == "ok"

    def click_menu(tabs):
        ctl("dock", "show")
        dock = tomllib.loads(ctl("dock", "state").stdout)
        x, y = first_bottom_icon(dock, width, height, 90)
        send(f"move {x} {y}")
        send("button 273 1")
        send("button 273 0")
        subprocess.run([args.wtype, "-s", "150", *["-k", "Tab"] * tabs, "-k", "Return"],
                       env=env, check=True, timeout=5)

    _, first, _ = fixture("--preview-red")
    _, second, _ = fixture("--preview-blue")
    stubborn, stubborn_key, stubborn_log = fixture("--dock-close-ignore")
    unrelated, unrelated_key, _ = fixture("--dock-close-other", other_id)

    # Each window row has two focus stops before the group close action.
    click_menu(6)
    wait(lambda: keys(app_id) == {stubborn_key}, seconds=5)
    wait(lambda: "close requested" in stubborn_log.read_text(), seconds=2)
    assert first not in keys(app_id) and second not in keys(app_id)
    assert stubborn.poll() is None and unrelated.poll() is None
    assert keys(other_id) == {unrelated_key}

    click_menu(1)
    if force:
        wait(lambda: not keys(app_id), seconds=5)
        stubborn.wait(timeout=3)
    else:
        wait(lambda: stubborn_log.read_text().count("close requested") == 2, seconds=5)
        assert keys(app_id) == {stubborn_key} and stubborn.poll() is None
        stubborn.terminate()
        stubborn.wait(timeout=3)
    assert unrelated.poll() is None and keys(other_id) == {unrelated_key}
    ctl("window", "close", *unrelated_key)
    wait(lambda: not keys(other_id), seconds=3)

    pointer.stdin.write("quit\n")
    pointer.stdin.flush()
    assert pointer.wait(timeout=3) == 0
    result = {"passed": True, "group_graceful_close": True, "unrelated_window_survives": True,
              "single_force_close": force, "single_graceful_fallback": not force}
    report.write_text(json.dumps(result, indent=2) + "\n")
    print(json.dumps(result), flush=True)
