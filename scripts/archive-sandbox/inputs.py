"""Construct an allowlist of public-to-this-worker regular files without following links."""

import hashlib
import json
import os
import resource
import stat
import time

DIR = os.O_DIRECTORY | os.O_CLOEXEC | os.O_RDONLY | os.O_NOFOLLOW
READ = os.O_CLOEXEC | os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK


class Pins:
    def __init__(self, deadline, attest=False):
        self.deadline = deadline
        self.fds = []
        self.ids = set()
        self.entries = 0
        self.observed = [] if attest else None
        self.max_fds = min(8192, resource.getrlimit(resource.RLIMIT_NOFILE)[0] - 32)

    def __enter__(self):
        return self

    def __exit__(self, *_):
        for fd in self.fds:
            os.close(fd)

    def open(self, path, flags):
        # Even parent components may be swapped; walk from a pinned '/' or cwd.
        head = os.open("/" if path.is_absolute() else ".", DIR)
        parts = path.parts[1:] if path.is_absolute() else path.parts
        try:
            if not parts or ".." in parts:
                raise ValueError("expected an explicit regular input")
            for part in parts[:-1]:
                new = os.open(part, DIR, dir_fd=head)
                os.close(head)
                head = new
            return os.open(parts[-1], flags, dir_fd=head)
        finally:
            os.close(head)

    @staticmethod
    def metadata(info):
        return (info.st_dev, info.st_ino, info.st_mode, info.st_size, info.st_mtime_ns, info.st_ctime_ns)

    def manifest(self):
        if self.observed is None:
            raise ValueError("input attestation not requested")
        result = hashlib.sha256(b"mosaic.pinned-inputs.v1\0")
        for digest in sorted(self.observed):
            result.update(digest)
        return result.hexdigest()

    def mount_input(self, path, name, options):
        def walk(fd, leaf, depth):
            try:
                self.entries += 1
                if (
                    depth > 64
                    or self.entries > 100000
                    or len(self.fds) >= self.max_fds
                    or time.monotonic() > self.deadline
                ):
                    raise ValueError("source tree exceeds confined mount limits")
                info = os.fstat(fd)
                if self.observed is not None:
                    row = json.dumps([leaf, self.metadata(info)], ensure_ascii=True, separators=(",", ":")).encode("ascii")
                    self.observed.append(hashlib.sha256(row).digest())
                if stat.S_ISDIR(info.st_mode):
                    options.extend(("--dir", leaf))
                    with os.scandir(fd) as entries:
                        for item in entries:
                            # O_PATH inspects type without opening devices, FIFOs or sockets.
                            handle = os.open(
                                item.name,
                                os.O_PATH | os.O_NOFOLLOW | os.O_CLOEXEC,
                                dir_fd=fd,
                            )
                            try:
                                child = os.fstat(handle)
                                if not (
                                    stat.S_ISDIR(child.st_mode)
                                    or stat.S_ISREG(child.st_mode)
                                ):
                                    raise ValueError(
                                        "only regular source files and directories are admitted"
                                    )
                                walk(
                                    os.open(
                                        f"/proc/self/fd/{handle}",
                                        os.O_RDONLY | os.O_CLOEXEC,
                                    ),
                                    leaf + "/" + item.name,
                                    depth + 1,
                                )
                            finally:
                                os.close(handle)
                    if self.observed is not None and self.metadata(info) != self.metadata(os.fstat(fd)):
                        raise ValueError("source directory changed during review")
                elif stat.S_ISREG(info.st_mode):
                    self.fds.append(fd)
                    options.extend(("--ro-bind-fd", str(fd), leaf))
                    self.ids.add((info.st_dev, info.st_ino))
                    fd = None
                else:
                    raise ValueError("source is not a regular file")
            finally:
                if fd is not None:
                    os.close(fd)

        fd = self.open(path, os.O_PATH | os.O_CLOEXEC | os.O_NOFOLLOW)
        try:
            mode = os.fstat(fd).st_mode
            if not (stat.S_ISREG(mode) or stat.S_ISDIR(mode)):
                raise ValueError("invalid input")
            walk(os.open(f"/proc/self/fd/{fd}", os.O_RDONLY | os.O_CLOEXEC), name, 0)
        finally:
            os.close(fd)

    def mount_output(self, path, options):
        fd = self.open(path, os.O_PATH | os.O_CLOEXEC | os.O_NOFOLLOW)
        self.fds.append(fd)
        info = os.fstat(fd)
        if (
            not (
                stat.S_ISREG(info.st_mode)
                and info.st_uid == os.getuid()
                and info.st_nlink == 1
                and info.st_size == 0
                and info.st_mode & 0o077 == 0
            )
            or (info.st_dev, info.st_ino) in self.ids
        ):
            raise ValueError(
                "output must be a new private staging file distinct from all inputs"
            )
        options.extend(("--bind-fd", str(fd), "/output/archive"))
