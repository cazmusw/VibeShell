"""Bounded input filters, shared by every archive writer before it sees a member."""
from fnmatch import fnmatchcase
from pathlib import PurePosixPath
import native


def patterns(value):
    if (not isinstance(value, list) or len(value) > 32 or
        any(not isinstance(p, str) or not p or len(p.encode()) > 256 or
            any(ord(c) < 32 for c in p) for p in value)):
        raise native.Failure("unsupported-option")
    return value


def matches(path, masks):
    return any(fnmatchcase(path if "/" in p else path.rsplit("/", 1)[-1], p)
               for p in masks)


def members(entries, selection):
    if not selection:
        yield from entries
        return
    if not isinstance(selection, dict) or selection.keys() - {
        "include", "exclude", "flat", "skip_temporary", "modified_from", "modified_through"
    }:
        raise native.Failure("unsupported-option")
    include = patterns(selection.get("include", []))
    exclude = patterns(selection.get("exclude", []))
    flat = selection.get("flat", False)
    temporary = selection.get("skip_temporary", False)
    if type(flat) is not bool or type(temporary) is not bool:
        raise native.Failure("unsupported-option")
    lo, hi = selection.get("modified_from"), selection.get("modified_through")
    if any(v is not None and type(v) is not int for v in (lo, hi)) or (
        lo is not None and hi is not None and lo > hi
    ):
        raise native.Failure("unsupported-option")
    if temporary:
        exclude = [*exclude, "*~", "*.tmp", ".#*", "~$*"]
    if not any((include, exclude, flat, lo is not None, hi is not None)):
        yield from entries
        return
    used = set()
    for path, st, fd in entries:
        pieces = PurePosixPath(path)
        if matches(path, exclude) or any(matches(str(p), exclude) for p in pieces.parents if str(p) != "."):
            continue
        if fd is None and (flat or include or lo is not None or hi is not None):
            continue
        if (include and not matches(path, include)) or (
            lo is not None and st.st_mtime_ns < lo * 1000000000
        ) or (hi is not None and st.st_mtime_ns >= (hi + 1) * 1000000000):
            continue
        target = pieces.name if flat else path
        if target in used:
            raise native.Failure("name-conflict")
        used.add(target)
        yield target, st, fd
    if not used:
        raise native.Failure("empty-selection")
