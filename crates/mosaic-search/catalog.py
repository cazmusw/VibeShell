"""Metadata-only, resumable per-directory SQLite cache. No file contents are opened."""
import contextlib
import fcntl
import itertools
import os
import sqlite3
import stat
import time
from pathlib import Path
from policy import norm, under
from query import display, fold

BATCH = 256
SCHEMA = """
CREATE TABLE IF NOT EXISTS items(
 path BLOB PRIMARY KEY, parent BLOB NOT NULL, folded TEXT NOT NULL, ext TEXT NOT NULL,
 mode INTEGER NOT NULL, size INTEGER NOT NULL, mtime INTEGER NOT NULL,
 dev TEXT NOT NULL, ino TEXT NOT NULL, stamp INTEGER NOT NULL) WITHOUT ROWID;
CREATE INDEX IF NOT EXISTS by_parent ON items(parent,path);
CREATE INDEX IF NOT EXISTS by_ext ON items(ext,path);
CREATE INDEX IF NOT EXISTS by_name ON items(folded,path);
CREATE TABLE IF NOT EXISTS dirs(path BLOB PRIMARY KEY, dev TEXT,ino TEXT,mtime INTEGER,ctime INTEGER) WITHOUT ROWID;
"""

def private(path):
    path = Path(path)
    path.mkdir(mode=0o700,parents=True,exist_ok=True)
    s = path.lstat()
    if not stat.S_ISDIR(s.st_mode) or s.st_uid != os.geteuid() or s.st_mode & 0o077:
        raise PermissionError("catalog directory is not private")
    return path

def owned_file(path):
    fd = os.open(path, os.O_CREAT | os.O_RDWR | os.O_NOFOLLOW,0o600)
    try:
        s = os.fstat(fd)
        if not stat.S_ISREG(s.st_mode) or s.st_uid != os.geteuid() or s.st_mode & 0o077 or s.st_nlink != 1:
            raise PermissionError("unsafe catalog file")
    finally: os.close(fd)

def hidden_path(path,root):
    return any(s.startswith(b".") for s in path[len(root.rstrip(b"/")):].split(b"/") if s)

def row_for(path, s):
    name = fold(display(os.path.basename(path)))
    return (path,os.path.dirname(path),name,os.path.splitext(name)[1][1:],s.st_mode,
            s.st_size,s.st_mtime_ns,str(s.st_dev),str(s.st_ino))

class Catalog:
    def __init__(self, directory):
        self.home = private(directory)
        self.path = self.home / "index.sqlite"
        owned_file(self.path)
        self.db = sqlite3.connect(self.path,timeout=10)
        try:
            self.db.execute("PRAGMA journal_mode=WAL")
            self.db.execute("PRAGMA synchronous=NORMAL")
            self.db.execute("PRAGMA temp_store=FILE")
            self.db.execute("PRAGMA cache_size=-4096")
            self.db.execute("PRAGMA max_page_count=262144") # 1 GiB for 4096-byte pages
            self.db.executescript(SCHEMA)
        except BaseException:
            self.db.close()
            raise
    def close(self):
        self.db.close()
    @contextlib.contextmanager
    def writer(self):
        lock = self.home / "scan.lock"
        owned_file(lock)
        fd = os.open(lock,os.O_NOFOLLOW|os.O_RDWR)
        try:
            fcntl.flock(fd,fcntl.LOCK_EX)
            yield
        finally: os.close(fd)
    def infer_key(self, fd):
        s = os.fstat(fd)
        return str(s.st_dev),str(s.st_ino),s.st_mtime_ns,s.st_ctime_ns
    def reconcile(self,root,mounts,recursive=True,hidden=False,system=False,force=False,watch=None):
        root = norm(root)
        # One writer across windows and processes. Directory freshness is proved
        # only after finishing that directory; interrupted work resumes on demand.
        with self.writer():
            self.db.executescript("""DROP TABLE IF EXISTS temp.frontier;
                DROP TABLE IF EXISTS temp.visited;
                CREATE TEMP TABLE frontier(id INTEGER PRIMARY KEY,path BLOB NOT NULL);
                CREATE TEMP TABLE visited(dev TEXT, ino TEXT, PRIMARY KEY(dev,ino)) WITHOUT ROWID;""")
            self.db.execute("INSERT INTO frontier(path) VALUES(?)",(root,))
            self.db.commit()
            while (edge := self.db.execute("SELECT id,path FROM frontier ORDER BY id LIMIT 1").fetchone()):
                seq,path = edge
                self.db.execute("DELETE FROM frontier WHERE id=?",(seq,))
                if (not system and (under(path,b"/nix/store") or
                    (path != root and os.path.basename(path) in (b".cache",b"node_modules",b"target",b".git")))) or under(path,os.fsencode(self.home)):
                    self.db.commit()
                    continue
                try: fd = mounts.readable_dir(path)
                except OSError:
                    self.db.commit()
                    continue
                try:
                    if not os.access(b".",os.X_OK,dir_fd=fd,effective_ids=True):
                        continue
                    key = self.infer_key(fd)
                    if self.db.execute("INSERT OR IGNORE INTO visited VALUES(?,?)",key[:2]).rowcount == 0:
                        continue
                    if watch: watch(fd,path)
                    old = self.db.execute("SELECT dev,ino,mtime,ctime FROM dirs WHERE path=?",(path,)).fetchone()
                    if old != key or force:
                        stamp = time.time_ns()
                        with os.scandir(fd) as entries:
                            for group in iter(lambda:list(itertools.islice(entries,BATCH)),[]):
                                records = []
                                for entry in group:
                                    child = os.path.join(path,os.fsencode(entry.name))
                                    if not mounts.allowed(child): continue
                                    try: s = entry.stat(follow_symlinks=False)
                                    except OSError: continue
                                    records.append(row_for(child,s))
                                self.db.executemany("INSERT OR REPLACE INTO items VALUES(?,?,?,?,?,?,?,?,?,?)",
                                                    ((*r,stamp) for r in records))
                                self.db.commit()
                                for r in records:
                                    if hidden or not hidden_path(r[0],root): yield r
                        # Do not advertise a stable scan if the directory changed mid-walk.
                        with self.db:
                            self.db.execute("DELETE FROM items WHERE parent=? AND stamp!=?",(path,stamp))
                            if self.infer_key(fd) == key:
                                self.db.execute("INSERT OR REPLACE INTO dirs VALUES(?,?,?,?,?)",(path,*key))
                    else:
                        for r in self.db.execute("SELECT path,parent,folded,ext,mode,size,mtime,dev,ino FROM items WHERE parent=? ORDER BY path",(path,)):
                            if hidden or not hidden_path(r[0],root): yield r
                    if recursive:
                        more = self.db.execute("SELECT path FROM items WHERE parent=? AND mode & 61440 = 16384",(path,))
                        self.db.executemany("INSERT INTO frontier(path) VALUES(?)",
                          ((p,) for (p,) in more if (hidden or not hidden_path(p,root)) and mounts.allowed(p)))
                except (FileNotFoundError,PermissionError,NotADirectoryError):
                    pass
                finally:
                    os.close(fd)
                    self.db.commit()
    def find(self,root,query,mounts,recursive=True,hidden=False):
        root = norm(root)
        prefix = root.rstrip(b"/") + b"/"
        # Component boundary as a binary half-open range, not a LIKE pattern.
        sql = "SELECT path,parent,folded,ext,mode,size,mtime,dev,ino FROM items WHERE "
        sql += "path>=? AND path<?" if recursive else "parent=?"
        args = [prefix,prefix[:-1]+b"0"] if recursive else [root]
        if query.ext is not None:
            sql += " AND ext=?"
            args.append(query.ext)
        with Validator(mounts) as validator:
            for row in self.db.execute(sql+" ORDER BY path",args):
                if not hidden and hidden_path(row[0],root): continue
                if (hit := validator.match(row,query)) is not None:
                    yield hit

class Validator:
    """Open parents through the current mount policy; never publish from a stale row."""
    def __init__(self,mounts):
        self.mounts = mounts
        self.parent,self.fd = None,None
    def __enter__(self): return self
    def __exit__(self,*_):
        if self.fd is not None: os.close(self.fd)
        self.fd = None
    def match(self,row,query):
        path,parent,name,ext = row[:4]
        full = fold(display(path))
        # Cheap text selector first; metadata filters must use the live stat.
        if query.names and not any(c in query.names[0] for c in "*?[") and query.names[0] not in full:
            return None
        if query.ext is not None and ext != query.ext: return None
        if not self.mounts.allowed(path): return None
        try:
            if self.parent != parent:
                self.__exit__()
                self.fd = self.mounts.readable_dir(parent)
                self.parent = parent
            if self.fd is None: return None
            if not os.access(b".",os.R_OK|os.X_OK,dir_fd=self.fd,effective_ids=True): return None
            s = os.stat(os.path.basename(path),dir_fd=self.fd,follow_symlinks=False)
        except OSError: return None
        if (str(s.st_dev),str(s.st_ino)) != row[7:9]: return None
        rank = query.score(name,full,ext,s.st_mode,s.st_size,s.st_mtime_ns)
        if rank is None: return None
        return path,name,ext,s.st_mode,s.st_size,s.st_mtime_ns,rank,str(s.st_dev),str(s.st_ino)
