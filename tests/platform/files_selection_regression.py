"""Selected deletion / metadata-only view in the disposable Files GUI fixture."""
import ctypes
import os
import re
import struct
import subprocess
import time


def monitor_directory_opens(folder):
    # inotify is only an observer of our own synthetic folders. No full-system tracing.
    libc = ctypes.CDLL(None, use_errno=True)
    fd = libc.inotify_init1(os.O_NONBLOCK | os.O_CLOEXEC)
    assert fd >= 0
    control = folder.parent / "watch-control"
    control.mkdir()
    dirs = [folder / "Nested fixture", folder / "Nested fixture/deeper", control]
    watches = [libc.inotify_add_watch(fd, os.fsencode(d), 0x20 | 0x01000000) for d in dirs]
    assert all(w >= 0 for w in watches)
    with os.scandir(control) as entries:
        list(entries)
    def finish():
        events = []
        try:
            while True:
                buf = os.read(fd, 65536)
                off = 0
                while off < len(buf):
                    wd, mask, _, name_size = struct.unpack_from("iIII", buf, off)
                    off += 16 + name_size
                    assert not mask & 0x4000, "observer overflowed"
                    if mask & 0x40000000 and mask & 0x20 and name_size == 0:
                        events.append(wd)
        except BlockingIOError:
            pass
        finally:
            os.close(fd)
        assert watches[2] in events, "directory-open control was not observed"
        assert not set(events).intersection(watches[:2]), "a displayed folder was opened for traversal"
    return finish


def check(trash, inventory, verify_no_walk, folder, root, env, snapshot, rect, at, wait, activate, capture, screen, tool, spawn, keyboard):
    def row(name):
        tree = snapshot()
        for path, e in tree.items():
            if e[6] != name or e[7] != 29:
                continue
            while path in tree:
                if tree[path][7] == 90:
                    return path
                path = tree[path][2][1]
        return None

    def button(name):
        return next((p for p, e in snapshot().items() if e[6] == name and e[7] == 43), None)

    def labels(p):
        tree = snapshot()
        return [e[6] for path, e in tree.items() if e[7] == 29 and under(tree, path, p)]

    def under(tree, path, parent):
        while path in tree:
            if path == parent:
                return True
            path = tree[path][2][1]
        return False

    def key(*args):
        subprocess.run([keyboard, *args], env=env, check=True, timeout=5)

    width, height, _ = screen()
    pointer = spawn([tool("mosaic-pointer-fixture", "*mosaic-pointer-fixture*/bin/mosaic-pointer-fixture"), str(2 * width), str(2 * height)], "pointer", pipe=True)

    def click(path):
        x, y, w, h = rect(path)
        for command in [f"move {2*(x+max(2,min(w//2,90)))+1} {2*(y+h//2)+1}", "button 272 1", "button 272 0"]:
            pointer.stdin.write(command + "\n")
            pointer.stdin.flush()
            assert pointer.stdout.readline().strip() == "ok"

    if not trash:
        directory = wait(lambda: row("Nested fixture"))
        regular = wait(lambda: row("alpha.txt"))
        # Actual column cells, including the empty Size cell (index 3).
        def size_cell(row_path):
            children = at(row_path, "Accessible.GetChildren")
            return labels(children[3][1])
        wait(lambda: any(t for t in size_cell(regular)))
        assert all(not x for x in size_cell(directory)), size_cell(directory)
        before = size_cell(regular)
        assert any(re.match(r"^9(?:\D|$)", text) for text in before), before
        payload = folder / "Nested fixture/deeper/data.bin"
        payload.write_bytes(b"z" * 20000)
        click(directory)
        time.sleep(.5)
        assert all(not x for x in size_cell(directory))
        assert size_cell(regular) == before
        # Test the actual paths used by both retired engines. The SQLite v2
        # database was named index.db (not *.sqlite); the daemon also owned a
        # per-session directory for its socket. A fresh private XDG starts empty.
        for residue in (root / "cache/mosaic-folder-index", root / "runtime/mosaic-folder-index",
                        root / "cache/mosaic-files/folder-sizes.json"):
            assert not residue.exists(), f"retired folder-size engine created {residue.relative_to(root)}"
        verify_no_walk()
        capture("files-metadata-only")
        print("PASS blank folder size before and after nested write; regular file retains size; private cache has no index", flush=True)
        return
    initial = {"alpha.txt", "delete-directory", "keep.txt"}
    first = wait(lambda: row("delete-directory"))
    click(first)
    wait(lambda: at(first, "Accessible.GetState")[0] & (1 << 23))
    key("-k", "Delete")
    # Old build: no irreversible selected-item action in Trash.
    accept = wait(lambda: button("Удалить навсегда"))
    key("-k", "Return")
    wait(lambda: not button("Удалить навсегда"))
    assert inventory() == initial
    key("-k", "Delete")
    wait(lambda: button("Удалить навсегда"))
    key("-k", "Escape")
    wait(lambda: not button("Удалить навсегда"))
    assert inventory() == initial
    key("-M", "shift", "-k", "Down", "-m", "shift")
    second = wait(lambda: row("alpha.txt"))
    wait(lambda: at(second, "Accessible.GetState")[0] & (1 << 23))
    previous_buttons = {p for p, e in snapshot().items() if e[7] == 43 and e[6] == "Удалить из корзины"}
    key("-k", "Menu")
    command = wait(lambda: next((p for p, e in snapshot().items()
                                 if p not in previous_buttons and e[7] == 43
                                 and e[6] == "Удалить из корзины" and rect(p)[2] > 0), None))
    activate(command)
    accept = wait(lambda: button("Удалить навсегда"))
    assert inventory() == initial
    capture("files-trash-confirm-selection")
    activate(accept)
    wait(lambda: inventory() == {"keep.txt"})
    wait(lambda: not row("alpha.txt") and not row("delete-directory"))
    assert row("keep.txt") and (root / "home/canary").read_text() == "keep"
    capture("files-trash-unselected-kept")
    assert (root / "share/Trash/files/keep.txt").read_text() == "untouched"

    print("PASS keyboard Delete/Enter default cancel/Escape; multi-select context menu confirmed, only selected file and folder removed, symlink target preserved", flush=True)
