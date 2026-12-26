"""Private GTK test: compare actual visible file tiles across directories and process restart."""
import json
from pathlib import Path
import subprocess
import time


def check(folder, env, snapshot, rect, wait, keyboard, files_command, restart, activate, tool, spawn, screen):
    def key(*args):
        subprocess.run([keyboard, *args], env=env, timeout=5, check=True)
        time.sleep(.18)

    def ctrl(keysym):
        key("-M", "ctrl", "-k", keysym, "-m", "ctrl")

    def page(directory):
        subprocess.run([*files_command, str(directory)], env=env, timeout=8, check=True)
        time.sleep(.35)

    def fixture(directory):
        directory.mkdir(exist_ok=True)
        marker = "." + directory.name + "-hidden"
        (directory / marker).write_text("hidden")
        (directory / ("z-big-" + directory.name)).write_bytes(b"x" * 32768)
        (directory / ("a-small-" + directory.name)).write_text("x")
        for letter in ("a", "z"):
            (directory / (letter + "-tie-" + directory.name)).write_bytes(b"T" * 150)
        return marker

    def tile(name, tree=None):
        tree = snapshot() if tree is None else tree
        for path, e in tree.items():
            if e[6] == name and e[7] == 56 and tree.get(e[2][1], [None] * 8)[7] == 55:
                x, y, w, h = rect(path)
                if x >= 0 and y >= 0 and w and h:
                    return (y, x)
        return False

    def item(name, role, tree=None):
        tree = snapshot() if tree is None else tree
        for p, e in tree.items():
            if e[6] == name and e[7] == role:
                x, y, w, h = rect(p)
                if x >= 0 and y >= 0 and w and h:
                    return p
        raise AssertionError(("missing visible widget", name, role))

    def menu_choice(shortcut, name):
        key("-M", "alt", "-k", shortcut, "-m", "alt")
        activate(item(name, 43))
        time.sleep(.25)

    def verify(directory, marker):
        tree = snapshot()
        assert tile(marker, tree), "open background tab did not inherit global icons and show-hidden"
        big, small = [tile(prefix + directory.name, tree) for prefix in ("z-big-", "a-small-")]
        assert big and small and big < small, (directory.name, big, small, "size descending")
        first, second = [tile(prefix + directory.name, tree) for prefix in ("z-tie-", "a-tie-")]
        assert first and second and first < second, (directory.name, first, second, "secondary name descending")

    original = fixture(folder)
    other = folder.parent / "other"
    third = folder.parent / "third"
    other_hidden, third_hidden = fixture(other), fixture(third)
    key("-k", "F5")  # Re-read the first folder after creating its synthetic marker.
    page(other)
    menu_choice("s", "По убыванию")  # Name descending, retained as tie-breaker.
    menu_choice("s", "Размер")
    menu_choice("s", "По убыванию")
    menu_choice("v", "Крупные значки")
    ctrl("h")
    verify(other, other_hidden)
    ctrl("Page_Up")
    verify(folder, original)
    gallery = folder.parent / "Media/My pictures"
    gallery_hidden = fixture(gallery)
    activate(item("Галерея", 43))
    wait(lambda: tile(gallery_hidden))
    verify(gallery, gallery_hidden)
    config = Path(env["XDG_CONFIG_HOME"]) / "mosaic-files/view.json"
    assert json.loads(config.read_text())["mode"] == "large", "Gallery changed the global presentation"
    key("-M", "alt", "-k", "Left", "-m", "alt")
    verify(folder, original)
    page(third)
    verify(third, third_hidden)
    for _ in range(3):
        ctrl("w")
    restart(third)
    wait(lambda: tile(third_hidden))
    verify(third, third_hidden)
    print("PASS existing tab, new directory, restart: large icons, hidden files, size descending with name-descending ties", flush=True)

    ctrl("1")
    info = item("Сведения", 62)
    activate(info)
    time.sleep(.3)
    def headers():
        tree = snapshot()
        return {name: rect(item(name, 20, tree)) for name in ("Имя", "Дата изменения", "Тип", "Размер")}

    before = headers()
    width, height, _ = screen()
    pointer = spawn([tool("mosaic-pointer-fixture", "*mosaic-pointer-fixture*/bin/mosaic-pointer-fixture"),
                     str(2 * width), str(2 * height)], "pointer", pipe=True)

    def pt(command):
        pointer.stdin.write(command + "\n")
        pointer.stdin.flush()
        assert pointer.stdout.readline().strip() == "ok"

    def drag(x0, y0, x1, y1):
        def move(x, y):
            pt(f"move {2*x+1} {2*y+1}")
            time.sleep(.09)
        move(x0, y0)
        pt("button 272 1")
        time.sleep(.12)
        for i in range(1, 9):
            move(x0 + (x1-x0)*i//8, y0 + (y1-y0)*i//8)
        pt("button 272 0")
        time.sleep(.4)

    x,y,w,h = before["Имя"]
    drag(x+w-1,y+h//2,x+w-73,y+h//2)
    resized = headers()
    assert resized["Имя"][2] < w-30, ("drag resize", before, resized)
    page(folder)
    assert headers() == resized, ("new tab layout", resized, headers())
    ctrl("w")
    ctrl("w")
    restart(other)
    wait(lambda: item("Имя", 20))
    assert headers() == resized, ("restart layout", resized, headers())
    print("PASS actual GTK header resize and explicit inspector state across a tab and restart", flush=True)

    # Exercise restoration of a saved, explicitly non-default order independently
    # of GTK/compositor drag gesture support in this private headless seat.
    ctrl("w")
    prefs = json.loads(config.read_text())
    prefs["order"] = ["kind", "name", "size", "modified"]
    config.write_text(json.dumps(prefs))
    restart(third)
    wait(lambda: item("Имя", 20))
    ordered = headers()
    assert [n for n, _ in sorted(ordered.items(), key=lambda it: it[1][0])] == [
        "Тип", "Имя", "Размер", "Дата изменения"
    ], ordered
    assert ordered["Имя"][2] == resized["Имя"][2], ("stable column IDs", resized, ordered)
    print("PASS native GTK restores saved column order and manual width by column identity", flush=True)
