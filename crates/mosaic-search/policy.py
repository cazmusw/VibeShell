"""Linux mount topology. An underlying autofs mount is not the active disk."""
import os
import re
import stat

LOCAL = frozenset(b"ext2 ext3 ext4 xfs btrfs f2fs jfs reiserfs zfs vfat msdos exfat ntfs ntfs3 fuseblk overlay tmpfs ramfs squashfs erofs iso9660 udf bcachefs".split())
PSEUDO = (b"/proc", b"/sys", b"/dev")
MOUNTINFO = "/proc/self/mountinfo"

def under(path, root):
    return path == root or path.startswith(root.rstrip(b"/") + b"/")

def norm(path):
    path = os.fsencode(path)
    if not path.startswith(b"/") or b".." in path.split(b"/") or b"\0" in path:
        raise ValueError("absolute lexical path required")
    return b"/" + os.path.normpath(path).lstrip(b"/")

class Mounts:
    def __init__(self, raw=None):
        self.live = raw is None
        if raw is None:
            with open(MOUNTINFO, "rb") as file:
                raw = file.read()
        self.by_path = {}
        self.by_id = {}
        for line in raw.splitlines():
            try:
                fields, suffix = line.split(b" - ", 1)
                parts = fields.split()
                mid, parent = map(int, parts[:2])
                path = re.sub(rb"\\(040|011|012|134)", lambda m: bytes([int(m[1], 8)]), parts[4])
                kind = suffix.split()[0]
            except (ValueError, IndexError):
                continue
            self.by_id[mid] = (parent, path, kind)
            self.by_path.setdefault(path, []).append(mid)
        # A mount atop another gives its predecessor as parent; ambiguous stacks
        # are refused rather than resolving (and waking) the path to investigate.
        self.children = {}
        for path, mids in self.by_path.items():
            covered = {self.by_id[mid][0] for mid in mids}
            tops = [mid for mid in mids if mid not in covered]
            self.by_path[path] = self.by_id[tops[0]][2] if len(tops) == 1 else b"unknown"
            self.children.setdefault(os.path.dirname(path),[]).append((path,tuple(mids),self.by_path[path]))
    def signature(self,path,disk):
        return repr((disk,sorted(self.children.get(path,()))))
    def mount(self, path):
        path = norm(path)
        while path not in self.by_path:
            if path == b"/":
                return None
            path = os.path.dirname(path)
        return path
    def allowed(self, path):
        path = norm(path)
        if any(under(path, p) for p in PSEUDO):
            return False
        return self.by_path.get(self.mount(path)) in LOCAL
    def readable_dir(self, path,scope=None):
        # Linux O_PATH does not activate a dormant automount. Check the descriptor's
        # actual mount before converting it into a readable directory handle.
        path = norm(path)
        if not self.allowed(path):
            raise PermissionError("not a local active mount")
        flags = os.O_PATH | os.O_DIRECTORY | os.O_NOFOLLOW
        fd = os.open(b"/", flags)
        try:
            prefix = b"/"
            for name in path.split(b"/"):
                if not name:
                    continue
                prefix = os.path.join(prefix, name)
                if not self.allowed(prefix):
                    raise PermissionError("excluded mount")
                nxt = os.open(name, flags, dir_fd=fd)
                os.close(fd)
                fd = nxt
                if self.live:
                    self._check_fd(fd)
                if scope is not None and under(prefix,scope) and not os.access(b".",os.R_OK|os.X_OK,dir_fd=fd,effective_ids=True):
                    raise PermissionError("ancestor is not enumerable")
            if self.live:
                self._check_fd(fd)
            return os.open("/proc/self/fd/%d" % fd, os.O_RDONLY | os.O_DIRECTORY)
        finally:
            os.close(fd)
    def _check_fd(self, fd):
        with open("/proc/self/fdinfo/%d" % fd, "rb") as stream:
            for line in stream:
                if line.startswith(b"mnt_id:"):
                    mid = int(line.split()[1])
                    if self.by_id.get(mid, (0, b"", b""))[2] in LOCAL:
                        return
                    break
        raise PermissionError("mount changed or unavailable")
