"""Synthetic, actual GTK + session indexer regression; no personal paths read."""

import os
import subprocess
import time
from files_index_cache import last_totals


NAMES = ("index-a", "index-b", "index-c")


def create_fixture(folder):
    for name, length in zip(NAMES, (8192, 16384, 16384)):
        child = folder / name
        child.mkdir()
        with (child / "fixture-data").open("wb") as stream:
            if name == "index-c":
                stream.truncate(length)  # sparse file: same logical key, different disk allocation
            else:
                stream.write(b"x" * length)
            stream.flush()
            os.fsync(stream.fileno())


def check(folder, root, command, keyboard, env, snapshot, rect, at, wait, activate, capture, pointer, english):
    allocated = "Allocated blocks" if english else "Выделенные блоки"
    verified = "Size up to date" if english else "Размер актуален"
    sort_title = "Sort" if english else "Сортировка"
    size_title = "Size" if english else "Размер"

    def row_for(tree, path):
        while path in tree and tree[path][7] != 90:
            path = tree[path][2][1]
        return path if path in tree else None

    def rows():
        tree = snapshot()
        result = {}
        for path, entry in tree.items():
            if entry[6] not in NAMES or entry[7] != 29:
                continue
            row = row_for(tree, path)
            if not row or rect(row)[2] <= 0 or rect(row)[3] <= 0 or not (at(row,"Accessible.GetState")[0] & (1 << 25)):
                continue
            values = [(p, e) for p, e in tree.items()
                      if e[7] == 29 and allocated in e[8] and row_for(tree, p) == row]
            if values:
                path_value, info = values[0]
                result[entry[6]] = {"row": row, "geometry": rect(row), "value": info[6],
                                    "description": info[8], "size_geometry": rect(path_value)}
        return result if len(result) == len(NAMES) else None

    def current():
        result = rows()
        return result if result and all(verified in r["description"] for r in result.values()) else None

    def order(result):
        return sorted(result, key=lambda n: result[n]["geometry"][1])

    def selected(row):
        return bool(at(row, "Accessible.GetState")[0] & (1 << 23))

    def pt(command):
        pointer.stdin.write(command + "\n")
        pointer.stdin.flush()
        assert pointer.stdout.readline().strip() == "ok"

    def formatted(n):
        if n < 1000:
            return f"{n} byte"  # accepts byte/bytes; only used for sparse block zero
        if n < 1_000_000:
            return f"{n/1000:.1f} kB"
        return f"{n/1_000_000:.1f} MB"

    def normalized(text):
        return " ".join(text.split())

    before = wait(current)
    assert (root / "runtime/mosaic-folder-index").is_dir(), "actual daemon runtime required"
    assert all(r["value"] and r["value"] not in ("—", "…") for r in before.values()), before
    assert order(before) == list(NAMES), before
    assert before["index-b"]["value"] == before["index-c"]["value"], before
    for name in NAMES:
        child = folder / name
        expected_logical = (child / "fixture-data").stat().st_size
        expected_allocated = sum(p.stat().st_blocks * 512 for p in (child, child / "fixture-data"))
        assert formatted(expected_logical) in normalized(before[name]["value"]), before[name]
        description = normalized(before[name]["description"])
        assert formatted(expected_allocated) in description or (expected_allocated == 0 and "0" in description), (name,expected_allocated,description)
    print("PASS distinct logical and allocated totals including sparse file", flush=True)
    assert all(r["geometry"][3] == 28 for r in before.values()), before
    capture("folder-index-known")

    x, y, w, h = before["index-a"]["geometry"]
    pt(f"move {2*(x+30)+1} {2*(y+h//2)+1}")
    pt("button 272 1")
    pt("button 272 0")
    wait(lambda: selected(before["index-a"]["row"]))

    marker = folder / "index-a" / "fixture-data"
    start = time.monotonic()
    marker.write_bytes(b"y" * 65536)
    samples = 0

    def changed_name_order():
        nonlocal samples
        result = rows()
        if not result:
            return None
        samples += 1
        assert order(result) == list(NAMES), result
        assert all(result[n]["value"] not in ("—", "…") for n in NAMES), result
        assert all(result[n]["geometry"] == before[n]["geometry"] for n in NAMES), result
        assert all(result[n]["size_geometry"] == before[n]["size_geometry"] for n in NAMES), result
        assert all(result[n]["row"] == before[n]["row"] for n in NAMES), result
        assert selected(result["index-a"]["row"]), result
        return result if result["index-a"]["value"] != before["index-a"]["value"] and verified in result["index-a"]["description"] else None

    changed = wait(changed_name_order)
    print(f"PASS name-sort coherent update: {samples} AT-SPI samples, observed {1000*(time.monotonic()-start):.1f} ms, row IDs/geometry and selection unchanged", flush=True)
    capture("folder-index-name-sort")

    def find_button(title, role):
        return next((p for p, e in snapshot().items() if e[6] == title and e[7] == role and rect(p)[2] > 0), None)

    activate(wait(lambda: find_button(sort_title, 62)))
    activate(wait(lambda: find_button(size_title, 43)))
    wait(lambda: (result := current()) and order(result) == ["index-b", "index-c", "index-a"])
    assert selected(wait(current)["index-a"]["row"]), "selection lost on sorting"
    start = time.monotonic()
    marker.write_bytes(b"z" * 4096)

    def changed_size_order():
        result = rows()
        if not result:
            return None
        assert all(result[n]["value"] not in ("—", "…") for n in NAMES), result
        assert all(result[n]["geometry"][3] == 28 for n in NAMES), result
        assert selected(result["index-a"]["row"]), result
        if order(result) == list(NAMES) and result["index-a"]["value"] != changed["index-a"]["value"]:
            return result
        return None

    result = wait(changed_size_order)
    assert result["index-b"]["value"] == result["index-c"]["value"], result
    print(f"PASS size-sort coherent reorder: observed {1000*(time.monotonic()-start):.1f} ms, stable equal keys and selected object", flush=True)
    capture("folder-index-size-sort")

    # A second real tab does not cancel the persistent index or discard the old
    # tab's row objects. Reopening retains the selection and numeric last value.
    other = root / "home" / "other-index-tab"
    other.mkdir()
    subprocess.run([*command,str(other)],env=env,check=True,timeout=8)
    empty = "This folder is empty" if english else "Папка пуста"
    wait(lambda: any(e[6]==empty for e in snapshot().values()))
    subprocess.run([keyboard,"-M","ctrl","-k","w","-m","ctrl"],env=env,check=True,timeout=6)
    reopened = wait(current)
    assert all(reopened[n]["value"]==result[n]["value"] for n in NAMES), reopened
    assert selected(reopened["index-a"]["row"]), reopened
    print("PASS actual tab switch retained last numeric sizes and selected object",flush=True)
    # Size-sort while scrolled: an offscreen item moves across the entire
    # viewport. Native object identity and the pixel scroll anchor must survive.
    scroll_fixture = root / "home" / "scroll-index-tab"
    scroll_fixture.mkdir()
    for i in range(80):
        child = scroll_fixture / f"scroll-{i:02}"
        child.mkdir()
        with (child / "fixture-data").open("wb") as stream:
            stream.truncate((i+1)*4096)
    subprocess.run([*command,str(scroll_fixture)],env=env,check=True,timeout=8)
    wait(lambda: last_totals(root/'cache',scroll_fixture/'scroll-79') is not None)
    activate(wait(lambda: find_button(sort_title,62)))
    activate(wait(lambda: find_button(size_title,43)))

    def scroll_rows():
        tree = snapshot()
        result = {}
        for path,entry in tree.items():
            name=entry[6]
            if entry[7]!=29 or not name.startswith('scroll-') or len(name)!=9:
                continue
            row=row_for(tree,path)
            if not row:
                continue
            box=rect(row)
            if box[1]<100 or box[1]>800 or box[2]<=0 or box[3]!=28 or not (at(row,"Accessible.GetState")[0] & (1<<25)):
                continue
            result[name]=(row,box)
        return result if result else None

    initial=wait(lambda: (result:=scroll_rows()) and 'scroll-00' in result and result)
    row,box=initial['scroll-00']
    x,y,w,h=box
    pt(f"move {2*(x+30)+1} {2*(y+h//2)+1}")
    pt("button 272 1")
    pt("button 272 0")
    wait(lambda:selected(row))
    subprocess.run([keyboard,"-k","Page_Down","-s","100","-k","Page_Down"],env=env,check=True,timeout=6)
    middle=wait(lambda:(result:=scroll_rows()) and min(result)>'scroll-05' and result)
    chosen=min(middle,key=lambda n:abs(middle[n][1][1]-450))
    row,box=middle[chosen]
    x,y,w,h=box
    pt(f"move {2*(x+30)+1} {2*(y+h//2)+1}")
    pt("button 272 1")
    pt("button 272 0")
    wait(lambda:selected(row))
    middle=wait(scroll_rows)
    anchor=min((name for name in middle if middle[name][1][1]>=124),key=lambda n:middle[n][1][1])
    # The fixture uses sparse data; no heavy writes or traversal of user files.
    with (scroll_fixture/'scroll-00/fixture-data').open('r+b') as stream:
        stream.truncate(1024*1024)
    wait(lambda:(total:=last_totals(root/'cache',scroll_fixture/'scroll-00')) and total[0]==1024*1024)
    time.sleep(.5) # allow bounded UI coalesce + committed sorter update
    after=wait(scroll_rows)
    assert anchor in after and after[anchor][1]==middle[anchor][1], (anchor,middle[anchor],after.get(anchor),sorted(after))
    assert chosen in after and selected(after[chosen][0]),(chosen,sorted(after))
    print(f"PASS scrolled size-sort anchor {anchor} at y={after[anchor][1][1]} and selected identity {chosen} preserved",flush=True)
    capture("folder-index-scroll-anchor")
    print("PASS actual numeric size, allocated description, localized status and stable 28px cells", flush=True)
