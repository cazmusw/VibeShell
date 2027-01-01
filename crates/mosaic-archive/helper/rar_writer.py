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


def require_rar5_output(target):
    """The selected component cannot silently substitute RAR4 or another container."""
    with open(target, 'rb') as result:
        if result.read(8) != b'Rar!\x1a\x07\x01\x00':
            raise native.Failure('rar-operation-failed')


class Manifest:
    def __init__(self, expected, directories):
        self.files = dict(expected)
        self.required_dirs = set(directories)
        self.allowed_dirs = set(directories)
        for key in (*expected, *directories):
            for parent in Path(key).parents:
                if str(parent) != ".":
                    self.allowed_dirs.add(str(parent))
        self.current = None

    def frame(self, tag, value):
        if tag == "E":
            name = value["path"].rstrip("/")
            if value["kind"] == "file" and name in self.files:
                self.current = hashlib.sha256(), self.files.pop(name)
            elif value["kind"] == "directory" and name in self.allowed_dirs:
                self.allowed_dirs.remove(name)
                self.required_dirs.discard(name)
                self.current = None
            else:
                raise native.Failure("incomplete-data")
        elif tag == "D" and self.current is not None:
            self.current[0].update(value)
        elif tag == "F" and self.current is not None:
            if self.current[0].digest() != self.current[1]:
                raise native.Failure("incomplete-data")
            self.current = None

    def finish(self):
        if self.current is not None or self.files or self.required_dirs:
            raise native.Failure("incomplete-data")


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
        require_rar5_output(target)
        run("t", [], target, root)
        # Independently validate the path and bytes from RARLAB. Do not copy output
        # on omissions, duplicate/special members or a decoder mismatch.
        manifest = Manifest(expected, directories)
        reader.walk(str(target), None, None, True, manifest.frame)
        manifest.finish()
        with target.open("rb") as src, open(destination, "wb") as out:
            shutil.copyfileobj(src, out, length=reader.CHUNK)
        progress.flush()


def repair(source, dest, emit):
    if not available():
        raise native.Failure("rar-unavailable")
    with open(source,"rb") as f:
        if not f.read(8).startswith(b"Rar!\x1a\x07"):
            raise native.Failure("unsupported-format")
    with tempfile.TemporaryDirectory(prefix="rar-repair-", dir="/tmp") as work:
        root=Path(work)
        origin=root/"source.rar"
        # Inputs are read-only pins, never execute a member or expose a user destination to RAR.
        origin.symlink_to(source)
        run("r",[],origin,root)
        candidates=[p for p in (root/"fixed.source.rar",root/"rebuilt.source.rar") if p.is_file() and not p.is_symlink()]
        if len(candidates)!=1:
            raise native.Failure("rar-operation-failed")
        result=candidates[0]
        run("t",[],result,root)
        files=0
        def verify(tag,value):
            nonlocal files
            if tag=="E" and value["kind"]=="file":files+=1
        reader.walk(str(result),None,None,True,verify)
        if not files:raise native.Failure("incomplete-data")
        with result.open("rb") as r,open(dest,"wb") as w:
            shutil.copyfileobj(r,w,length=reader.CHUNK)
        emit("P",files)
