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
    if with_search:
        outside = root.parent / (root.name + "-outside")
        outside.mkdir(mode=0o700)
        (outside / "mosaic-global-zebra-unique.txt").write_text("outside-HOME fixture")
        nested = root / "home/test-rows/deep/levels/server/src"
        nested.mkdir(parents=True)
        (nested / "mosaic-nested-lion.txt").write_text("default recursive scope")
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

    def result(modal=False, needle=marker, location="/fixture-volume"):
        tree = snapshot()
        for path, e in tree.items():
            if needle not in e[6] or location not in e[6] + e[8]:
                continue
            frame = ancestor(tree, path, 23)
            if frame and (tree[frame][6] == modal_title) == modal and (modal or e[7] == 43):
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

    # Default is the current subtree. The outside-HOME fixture is reachable only
    # after selecting Entire system, never by an accidental or second global walk.
    key("-M", "ctrl", "-k", "f", "-m", "ctrl", "mosaic-nested-lion")
    wait(lambda: result(needle="mosaic-nested-lion.txt", location="/deep/levels/server/src"))
    assert focused("Поиск"), "the live result must not steal typing focus"
    key("-M", "ctrl", "-k", "a", "-m", "ctrl", "mosaic-global-zebra")
    wait(lambda: any("Поиск завершён" in e[8] and "Найдено: 0" in e[8] for e in snapshot().values()))
    assert not result(), "recursive scope leaked an outside result"
    scope = wait(lambda: next((p for p,e in snapshot().items() if e[6]=="Область поиска"),None))
    at(scope, "Component.GrabFocus")
    key("-k","space")
    wait(lambda: any(e[6]=="Вся система" for e in snapshot().values()))
    key("-k","Home","-k","Down","-k","Down","-k","Down","-k","Down","-k","Return")
    wait(result)
    key("-M","ctrl","-k","f","-m","ctrl","-M","ctrl","-k","a","-m","ctrl","fixture-no-such-name")
    wait(lambda: not result())
    key("-M","ctrl","-k","a","-m","ctrl","mosaic-global-zebra","-k","Return")
    wait(lambda: result(True))
    key("-k","Escape")
    hit = wait(result)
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
    print("PASS search: default nested match, explicit whole-system outside HOME, "
          "typing focus, latest query, virtual result, restore selection and Escape.", flush=True)
