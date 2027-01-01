"""Bounded failure evidence for the private Files DnD integration fixture."""
from collections import Counter, deque
import re


def target_chain(tree, path):
    result = []
    seen = set()
    while path in tree and path not in seen and len(result) < 20:
        seen.add(path)
        e = tree[path]
        result.append(dict(object=path, name=e[6], role=e[7], description=e[8], states=e[9]))
        path = e[2][1]
    return result


# Never publish a whole protocol dump. Record only the Files client in the
# synthetic seat, bounded to the current case, excluding unrelated protocols.
def protocol_report(path, offset):
    pattern = re.compile(r"\b(wl_(?:pointer|data_device|data_offer|data_source))[@#]\d+\.(\w+)\(")
    counts, first, last = Counter(), [], deque(maxlen=40)
    product = deque(maxlen=24)
    with path.open("rb") as stream:
        stream.seek(offset)
        for raw in stream:
            line = raw[:360].decode("utf-8", "replace").strip()
            if "MOSAIC_FILES_DND" in line:
                key = "product"
                product.append(line)
            elif any(x in line for x in ("Gtk-WARNING", "Gtk-CRITICAL", "Gdk-WARNING", "panicked at")):
                key = "process_warning"
            elif m := pattern.search(line):
                if m[2] == "frame":
                    continue
                key = ".".join(m.groups())
            else:
                continue
            counts[key] += 1
            if len(first) < 24:
                first.append(line)
            else:
                last.append(line)
    return dict(counts=dict(counts), events=first + list(last), product=list(product))
