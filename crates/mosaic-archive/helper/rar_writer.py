"""Optional RARLAB writer inside the existing codec sandbox. No binary or licence is shipped."""
import hashlib
import os
from pathlib import Path
import shutil
import subprocess
import tempfile

import native
import reader
from writer import sources, Progress
from selection import members


def available():
    path = os.environ.get("MOSAIC_RAR", "")
    return path.startswith("/") and os.path.isfile(path) and os.access(path, os.X_OK)


def switches(opts):
    method = opts.get("method")
    level = opts.get("level")
    threads = opts.get("threads")
    recovery = opts.get("recovery_percent")
    solid = opts.get("solid")
    if (method not in (None, "rar", "store") or
        (level is not None and (type(level) is not int or not 0 <= level <= 5)) or
        (threads is not None and (type(threads) is not int or not 1 <= threads <= 64)) or
        (recovery is not None and (type(recovery) is not int or not 0 <= recovery <= 10)) or
        (solid is not None and type(solid) is not bool) or
        any(opts.get(k) is not None for k in ("dictionary_bytes", "volume_bytes", "comment")) or
        opts.get("encrypt_names")):
        raise native.Failure("unsupported-option")
    return [f"-m{0 if method == 'store' else 3 if level is None else level}",
            f"-mt{threads or 1}"] + (["-s"] if solid else []) + ([f"-rr{recovery}"] if recovery else [])


def run(verb, opts, target, cwd):
    # No shell, user-supplied filename arguments, password, network, or interactive requests.
    args = [os.environ["MOSAIC_RAR"], verb, "-cfg-", "-@", "-idq", "-p-", *opts, "--", str(target)]
    proc = subprocess.run(args, cwd=cwd, stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL,
                          stderr=subprocess.DEVNULL, env={"LC_ALL":"C.UTF-8","TZ":"UTC","HOME":"/home/worker","PATH":"/tools"})
    if proc.returncode != 0:
        raise native.Failure("rar-operation-failed")


def create(paths, names, destination, opts, password, emit):
    if not available():
        raise native.Failure("rar-unavailable")
    if password is not None:
        raise native.Failure("unsupported-encryption")
    flags = switches(opts)
    progress = Progress(emit)
    with tempfile.TemporaryDirectory(prefix="rar-job-", dir="/tmp") as work:
        root = Path(work) / "inputs"
        root.mkdir(mode=0o700)
        target = Path(work) / "archive.rar"
        expected = {}
        directories = set()
        for key, st, fd in members(sources(paths, names), opts.get("selection")):
            path = root / key
            if fd is None:
                path.mkdir(mode=0o700, parents=True, exist_ok=True)
                directories.add(key)
            else:
                path.parent.mkdir(parents=True, exist_ok=True)
                digest = hashlib.sha256()
                with path.open("xb") as out:
                    while data := os.read(fd, reader.CHUNK):
                        progress.add(len(data))
                        digest.update(data)
                        out.write(data)
                if path.stat().st_size != st.st_size or os.fstat(fd).st_mtime_ns != st.st_mtime_ns:
                    raise native.Failure("source-changed")
                os.chmod(path, st.st_mode & 0o777)
                os.utime(path, ns=(st.st_mtime_ns, st.st_mtime_ns))
                expected[key] = digest.digest()
        run("a", ["-r", *flags], target, root)
        run("t", [], target, root)
        # Independently validate the path and bytes from RARLAB. Do not copy output
        # on omissions, duplicate/special members or a decoder mismatch.
        remaining = dict(expected)
        current = None
        def verify(tag, value):
            nonlocal current
            if tag == "E":
                name = value["path"].rstrip("/")
                if value["kind"] == "file" and name in remaining:
                    current = (hashlib.sha256(), remaining.pop(name))
                elif value["kind"] == "directory":
                    directories.discard(name)
                    current = None
                else:
                    raise native.Failure("incomplete-data")
            elif tag == "D" and current is not None:
                current[0].update(value)
            elif tag == "F" and current is not None:
                if current[0].digest() != current[1]:
                    raise native.Failure("incomplete-data")
                current = None
        reader.walk(str(target), None, None, True, verify)
        if remaining or directories:
            raise native.Failure("incomplete-data")
        with target.open("rb") as src, open(destination, "wb") as out:
            shutil.copyfileobj(src, out, length=reader.CHUNK)
        progress.flush()
