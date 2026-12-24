"""Private filesystem namespace and live-search scenario for the Files GUI fixture."""

import os
import shutil
import subprocess
import time


def sandbox_for(root, binary, with_search):
    # A synthetic HOME alone does not isolate a system-wide search. Expose runtime
    # files for the loader through a symlink (which the name walker does not follow).
    # In particular the real /home, /tmp, /mnt and /run are never mounted here.
    argv = [
        shutil.which("bwrap") or "bwrap", "--die-with-parent", "--unshare-pid", "--unshare-net",
        "--tmpfs", "/", "--dev", "/dev", "--proc", "/proc",
        "--ro-bind", "/nix/store", "/dev/fixture-nix-store", "--dir", "/nix",
        "--symlink", "/dev/fixture-nix-store", "/nix/store",
        "--dir", "/run/current-system", "--symlink", os.path.realpath("/run/current-system/sw"), "/run/current-system/sw",
        "--dir", "/etc", "--symlink", os.path.realpath("/etc/fonts"), "/etc/fonts",
        "--dir", "/tmp", "--bind", str(root), str(root),
        "--ro-bind", str(binary), "/dev/mosaic-fixture-files", "--chdir", "/",
    ]
    # The independent indexer is a sibling of the actual Files executable.
    # Bind just this binary, not its parent directory or any user filesystem.
    daemon = binary.with_name("mosaic-folder-index")
    if daemon.is_file():
        argv.extend(("--ro-bind", str(daemon), "/dev/mosaic-folder-index"))
    if with_search:
        outside = root.parent / (root.name + "-outside")
        outside.mkdir(mode=0o700)
        (outside / "mosaic-global-zebra-unique.txt").write_text("outside-HOME fixture")
        argv.extend(("--ro-bind", str(outside), "/fixture-volume"))
    return [*argv, "--", "/dev/mosaic-fixture-files"]


def check(snapshot, at, activate, wait, keyboard, env):
    marker = "mosaic-global-zebra-unique.txt"
    modal_title = "Поиск по системе"

    def key(*args):
        subprocess.run([keyboard, *args], env=env, check=True, timeout=6)

    def ancestor(tree, child, role):
        while child in tree:
            entry = tree[child]
            if entry[7] == role:
                return child
            child = entry[2][1]
        return None

    def result(modal=False):
        tree = snapshot()
        for path, e in tree.items():
            if e[7] == 43 and marker in e[6] and "/fixture-volume" in e[6] + e[8]:
                frame = ancestor(tree, path, 23)
                if frame and (tree[frame][6] == modal_title) == modal:
                    return path
        return None

    def selected():
        tree = snapshot()
        for path, e in tree.items():
            if e[6] == marker and e[7] == 29:
                row = ancestor(tree, path, 90)
                if row and at(row, "Accessible.GetState")[0] & (1 << 23):
                    return True
        return False

    def focused(name):
        return next((p for p, e in snapshot().items()
                     if name in e[6] and at(p, "Accessible.GetState")[0] & (1 << 12)), None)

    key("-M", "ctrl", "-k", "f", "-m", "ctrl", "mosaic-global-zebra")
    wait(result)
    assert focused("Поиск"), "the live result must not steal typing focus"
    key("-M", "ctrl", "-k", "a", "-m", "ctrl", "fixture-no-such-name")
    wait(lambda: not result())
    key("-M", "ctrl", "-k", "a", "-m", "ctrl", "mosaic-global-zebra", "-k", "Return")
    hit = wait(lambda: result(True))
    activate(hit)
    wait(selected)
    key("-M", "ctrl", "-k", "l", "-m", "ctrl")
    address = wait(lambda: focused("Путь к папке"))
    assert at(address, "Text.GetText", "--", "0", "-1") == "/fixture-volume"
    key("-k", "Escape", "-M", "ctrl", "-k", "f", "-m", "ctrl", "mosaic-global-zebra")
    wait(result)
    key("-k", "Escape")
    time.sleep(.5)
    assert not result()
    print("PASS live search: outside HOME and current folder, focus, latest query, "
          "expanded results, selected file and correct parent, Escape.", flush=True)
