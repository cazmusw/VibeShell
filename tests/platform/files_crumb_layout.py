"""Real GTK breadcrumb and fixed icon-canvas regression in the private fixture."""

import subprocess


def check(folder, command, env, snapshot, rect, wait, activate, capture, screen):
    short = "fixture-folder"
    long = "Long directory name " * 6 + "end"
    (folder / short).mkdir()
    deep = folder / long / "level-a" / "level-b" / "level-c"
    deep.mkdir(parents=True)

    def navigate(path):
        subprocess.run([*command, str(path)], env=env, check=True, timeout=8)

    def find_toggle(name):
        return next((p for p, e in snapshot().items()
                     if e[6] == name and e[7] == 62 and rect(p)[2] > 0), None)

    def open_crumb(name):
        # Activate the native GtkMenuButton's inner toggle via AT-SPI. The
        # outer accessible push button is only a wrapper in GTK 4.22.
        activate(wait(lambda: find_toggle(name)))

    def buttons(names):
        items = {e[6]: (p, rect(p)) for p, e in snapshot().items()
                 if e[6] in names and e[7] == 43 and rect(p)[2] > 0}
        return items if all(name in items for name in names) else None

    def widths(items):
        result = [r[2] for _, r in items.values()]
        print("breadcrumb row widths:", result, flush=True)
        assert min(result) >= 150, result
        assert max(result) < screen()[0], result

    def geometry():
        result = {}
        tree = snapshot()
        for p, e in tree.items():
            if e[6] not in (short, "alpha.txt") or e[7] != 29:
                continue
            ancestor = p
            while ancestor in tree and tree[ancestor][7] != 90:
                ancestor = tree[ancestor][2][1]
            if ancestor not in tree:
                continue
            row = rect(ancestor)
            label = rect(p)
            if row[2] > 0 and label[2] > 0:
                result[e[6]] = (row, label)
        return result if len(result) == 2 else None

    navigate(folder)
    rows = wait(geometry)
    print("actual file and folder name geometry:", rows, flush=True)
    assert len({label[0] - row[0] for row, label in rows.values()}) == 1, rows
    assert {row[3] for row, _ in rows.values()} == {28}, rows
    capture("aligned-file-folder-icons")

    # Root is the bwrap fixture's synthetic root, not the user's real FS.
    navigate("/")
    open_crumb("Вложенные папки: /")
    root_rows = wait(lambda: buttons(("dev", "etc", "nix", "proc", "run", "tmp")))
    widths(root_rows)
    capture("root-crumb")
    activate(root_rows["tmp"][0])
    wait(lambda: find_toggle("Вложенные папки: tmp"))

    navigate(folder)
    open_crumb("Вложенные папки: test-rows")
    children = wait(lambda: buttons((short, long)))
    widths(children)
    capture("long-crumb")
    activate(children[long][0])
    wait(lambda: find_toggle("Вложенные папки: " + long))

    # The collapsed ancestor menu must use the same readable width contract.
    navigate(deep)
    open_crumb("Родительские папки")
    parents = wait(lambda: buttons(("test-rows", long, "level-a")))
    widths(parents)
    capture("ancestor-crumb")
    activate(parents["test-rows"][0])
    wait(lambda: find_toggle("Вложенные папки: test-rows"))
    assert wait(geometry) == rows, "reopened rows must keep the same allocations"
    print("PASS actual root/long/ancestor navigation, uniform 28px icon rows and alignment", flush=True)
