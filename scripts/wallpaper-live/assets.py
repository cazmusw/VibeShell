"""An immutable, bounded snapshot of files a selected local entry actually references."""
import hashlib
from html.parser import HTMLParser
import json
import os
import re
import stat
from pathlib import Path, PurePosixPath
from urllib.parse import unquote, urlsplit

ALLOWED = frozenset("html htm css js mjs json png jpg jpeg gif apng webp avif svg ico woff woff2 ttf otf mp4 webm ogg wav".split())
# Collect declared URL-like strings, CSS url()s and module imports. Runtime-only
# paths not in this graph are deliberately unavailable.
REFERENCES = re.compile(r"""(?:["']([^"'\x00-\x1f<>]{1,256})["']|url\(\s*([^\s'"()]{1,256})\s*\))""")
LIMIT = 64 * 1024 * 1024
FILE_LIMIT = 128

def relative(name, parent=PurePosixPath(".")):
    value = urlsplit(name)
    if value.scheme or value.netloc or not value.path:
        return None
    raw = unquote(value.path)
    if "\\" in raw or "\0" in raw or raw.startswith("/"):
        return None
    parts = list(parent.parts)
    for p in PurePosixPath(raw).parts:
        if p == "..":
            if not parts:
                return None
            parts.pop()
        elif p.startswith(".") or ":" in p:
            return None
        else:
            parts.append(p)
    if not parts:
        return None
    result = PurePosixPath(*parts)
    if result.suffix.lower().lstrip(".") not in ALLOWED:
        return None
    return str(result)

def read(root_fd, name, limit):
    parts = PurePosixPath(name).parts
    current = os.dup(root_fd)
    try:
        for directory in parts[:-1]:
            nxt = os.open(directory, os.O_DIRECTORY | os.O_NOFOLLOW, dir_fd=current)
            os.close(current)
            current = nxt
        fd = os.open(parts[-1], os.O_RDONLY | os.O_NONBLOCK | os.O_NOFOLLOW, dir_fd=current)
        with os.fdopen(fd, "rb") as f:
            metadata = os.fstat(f.fileno())
            immutable = os.readlink(f"/proc/self/fd/{root_fd}").startswith("/nix/store/")
            if metadata.st_nlink != 1 and not immutable:
                raise ValueError("Hard linked project assets are not permitted")
            if not stat.S_ISREG(metadata.st_mode) or metadata.st_size > limit:
                raise ValueError("Non-regular or oversized project asset")
            data = f.read(limit + 1)
            if len(data) > limit:
                raise ValueError("Project asset exceeds the memory limit")
            return data
    finally:
        os.close(current)

class Dependencies(HTMLParser):
    def handle_starttag(self, tag, attrs):
        values = dict(attrs)
        link = values.get("href") if tag == "link" and "stylesheet" in (values.get("rel") or "").lower().split() else None
        target = values.get("src") if tag == "script" else link
        if target and (urlsplit(target).scheme or urlsplit(target).netloc):
            raise ValueError("This project requires an external script or stylesheet; the offline browser will not load it")

def snapshot(manifest, inspect_only=False):
    manifest = Path(manifest)
    if not manifest.is_absolute() or manifest.name.lower() != "project.json":
        raise ValueError("Choose a local project.json")
    root = manifest.parent.resolve(strict=True)
    if root == Path("/") or root == Path.home() or root in Path.home().parents:
        raise ValueError("Select a dedicated project directory, not the home or filesystem root")
    fd = os.open(root, os.O_DIRECTORY | os.O_NOFOLLOW)
    try:
        body = read(fd, manifest.name, 256 * 1024)
        meta = json.loads(body.decode("utf-8-sig"))
        entry = relative(meta.get("file", ""))
        kind = str(meta.get("type", meta.get("fileType", ""))).lower()
        if not entry or kind not in {"web", "scene"}:
            raise ValueError("Expected an unpacked Web or 2D Scene project")
        if kind == "scene":
            from scene import prepare
            return prepare(fd, entry, meta, body)
        if not entry.lower().endswith((".html", ".htm")):
            raise ValueError("Web entry must be HTML")
        if inspect_only:
            # Cataloguing probes the entry only; dependencies are opened when the owner
            # reviews this version, not while scanning a library of untrusted manifests.
            read(fd, entry, 2 * 1024 * 1024)
            return kind, entry, {}
        files = {"project.json": body}
        pending = [entry]
        total = len(body)
        while pending:
            name = pending.pop()
            if name in files:
                continue
            if len(files) >= FILE_LIMIT:
                raise ValueError("Too many referenced project files")
            try:
                blob = read(fd, name, LIMIT - total)
            except FileNotFoundError:
                if name == entry:
                    raise
                continue
            files[name] = blob
            total += len(blob)
            if name.lower().endswith((".htm",".html")):
                if len(blob)>2*1024*1024: raise ValueError("Oversized Web document")
                Dependencies().feed(blob.decode("utf-8-sig"))
            if name.lower().endswith((".htm", ".html", ".css", ".js", ".mjs")):
                if len(blob) > 2 * 1024 * 1024:
                    raise ValueError("Oversized Web document")
                parent = PurePosixPath(name).parent
                for a, b in REFERENCES.findall(blob.decode("utf-8-sig")):
                    try:
                        other = relative(a or b, parent)
                    except ValueError:
                        continue
                    if other and other not in files and other not in pending:
                        pending.append(other)
                    if len(pending) > FILE_LIMIT:
                        raise ValueError("Too many asset references")
        return kind, entry, files
    finally:
        os.close(fd)

def fingerprint(files):
    digest = hashlib.sha256()
    for name in sorted(files):
        key = name.encode()
        data = files[name]
        for piece in [key, data]:
            digest.update(len(piece).to_bytes(8, "big"))
            digest.update(piece)
    return digest.hexdigest()
