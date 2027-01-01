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


class DndMatrixFailure(AssertionError):
    """The suite ran to completion but at least one post-release check failed."""


class CaseResults:
    def __init__(self):
        self.failures = []

    def verify(self, name, check, report):
        try:
            check()
        except (AssertionError, TimeoutError) as err:
            self.failures.append(name)
            report(err)
            return False
        return True

    def finish(self):
        if self.failures:
            raise DndMatrixFailure("Failed Files DnD checks: " + ", ".join(self.failures))


def keyboard_report(path, offset):
    """Only modifier masks and key press/release states on this private seat."""
    messages = deque(maxlen=32)
    pattern = re.compile(r"\b(wl_keyboard|zwp_virtual_keyboard_v1)[@#]\d+\.(key|modifiers)\(([\d, ]+)\)")
    with path.open("rb") as stream:
        stream.seek(offset)
        for raw in stream:
            line = raw[:360].decode("utf-8", "replace")
            if re.search(r"\bwl_data_device[@#]\d+\.drop\(\)", line):
                messages.append(("wl_data_device.drop", []))
            elif m := pattern.search(line):
                args = [int(value) for value in m[3].split(",")]
                # Ignore keycodes, keymaps, arbitrary text, serials and timestamps.
                if m[2] == "key" and args[-1] in (0, 1):
                    messages.append((m[1] + ".key", args[-1:]))
                elif m[2] == "modifiers" and len(args) in (4, 5):
                    messages.append((m[1] + ".modifiers", args[-4:]))
    return list(messages)
