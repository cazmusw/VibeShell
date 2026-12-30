"""Metadata-only, resumable per-directory SQLite cache. No file contents are opened."""
import contextlib
import fcntl
import itertools
import os
import sqlite3
import stat
import time
import tempfile
from pathlib import Path
from policy import norm, under
from query import display, fold

BATCH = 256
SCHEMA = """
CREATE TABLE IF NOT EXISTS items(
 path BLOB PRIMARY KEY, parent BLOB NOT NULL, folded TEXT NOT NULL, ext TEXT NOT NULL,
 mode INTEGER NOT NULL, size INTEGER NOT NULL, mtime INTEGER NOT NULL,
 dev TEXT NOT NULL, ino TEXT NOT NULL, stamp INTEGER NOT NULL);
CREATE INDEX IF NOT EXISTS by_parent ON items(parent);
CREATE INDEX IF NOT EXISTS by_ext ON items(ext);
CREATE INDEX IF NOT EXISTS by_name ON items(folded);
CREATE TABLE IF NOT EXISTS dirs(path BLOB PRIMARY KEY, dev TEXT,ino TEXT,mtime INTEGER,ctime INTEGER,policy TEXT) WITHOUT ROWID;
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
        # Serialize cache initialization/recovery separately from normal scans.
        lock = self.home / "initialize.lock"
        owned_file(lock)
        with open(lock,"rb") as gate:
            fcntl.flock(gate.fileno(),fcntl.LOCK_EX)
            try:
                self.db = self._connect()
            except sqlite3.DatabaseError as exc:
                if getattr(exc,"sqlite_errorcode",0) & 255 not in (sqlite3.SQLITE_CORRUPT,sqlite3.SQLITE_NOTADB):
                    raise
                # No reader may be cut away from a live database. Every opened
                # catalog holds a shared lease; rebuild only when no lease exists.
                lease = self.home / "readers.lock"
                owned_file(lease)
                with open(lease,"rb") as readers:
                    fcntl.flock(readers.fileno(),fcntl.LOCK_EX | fcntl.LOCK_NB)
                    stamp=str(time.time_ns())
                    for ext in ("","-wal","-shm"):
                        source=Path(str(self.path)+ext)
                        if source.exists(): source.rename(str(source)+".corrupt-"+stamp)
                    self.db=self._connect()
            lease=self.home/"readers.lock";owned_file(lease)
            self.lease=open(lease,"rb")
            fcntl.flock(self.lease.fileno(),fcntl.LOCK_SH)
    def _connect(self):
        owned_file(self.path)
        db=sqlite3.connect(self.path,timeout=10)
        try:
            db.execute("PRAGMA journal_mode=WAL")
            db.execute("PRAGMA synchronous=NORMAL")
            db.execute("PRAGMA temp_store=FILE")
            db.execute("PRAGMA cache_size=-4096")
            db.execute("PRAGMA max_page_count=262144")
            db.executescript(SCHEMA)
            if 'policy' not in {r[1] for r in db.execute('PRAGMA table_info(dirs)')}:
                db.execute("ALTER TABLE dirs ADD COLUMN policy TEXT")
            return db
        except BaseException:
            db.close()
            raise
    def close(self):
        self.db.close()
        self.lease.close()
    @contextlib.contextmanager
    def writer(self, waiting=None):
        lock = self.home / "scan.lock"
        owned_file(lock)
        fd = os.open(lock,os.O_NOFOLLOW|os.O_RDWR)
        try:
            while True:
                try:
                    fcntl.flock(fd,fcntl.LOCK_EX|fcntl.LOCK_NB)
                    break
                except BlockingIOError:
                    if waiting: waiting()
                    time.sleep(.15)
            yield
        finally: os.close(fd)
    def infer_key(self, fd):
        s = os.fstat(fd)
        return str(s.st_dev),str(s.st_ino),s.st_mtime_ns,s.st_ctime_ns
    def reconcile(self,root,mounts,recursive=True,hidden=False,system=False,force=False,watch=None,yield_cached=True,one_mount=False,waiting=None):
        root = norm(root)
        runtime=os.environ.get("XDG_RUNTIME_DIR")
        sessions=os.fsencode(os.path.join(runtime,"mosaic-search-sessions") if runtime and os.path.isabs(runtime) else os.path.join(tempfile.gettempdir(),"mosaic-search-sessions-%d"%os.geteuid()))
        # One writer across windows and processes. Directory freshness is proved
        # only after finishing that directory; interrupted work resumes on demand.
        disk=mounts.mount(root) if one_mount else None
        with self.writer(waiting):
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
                    (path != root and os.path.basename(path) in (b".cache",b"node_modules",b"target",b".git")))) or under(path,os.fsencode(self.home)) or under(path,sessions):
                    self.db.commit()
                    continue
                try: fd = mounts.readable_dir(path,root)
                except OSError:
                    self.db.commit()
                    continue
                try:
                    if not os.access(b".",os.X_OK,dir_fd=fd,effective_ids=True):
                        continue
                    key = (*self.infer_key(fd),mounts.signature(path,disk))
                    if self.db.execute("INSERT OR IGNORE INTO visited VALUES(?,?)",key[:2]).rowcount == 0:
                        continue
                    if watch: watch(fd,path)
                    old = self.db.execute("SELECT dev,ino,mtime,ctime,policy FROM dirs WHERE path=?",(path,)).fetchone()
                    if old != key or force:
                        stamp = time.time_ns()
                        with os.scandir(fd) as entries:
                            for group in iter(lambda:list(itertools.islice(entries,BATCH)),[]):
                                records = []
                                for entry in group:
                                    child = os.path.join(path,os.fsencode(entry.name))
                                    if not mounts.allowed(child) or disk is not None and mounts.mount(child)!=disk: continue
                                    try: s = entry.stat(follow_symlinks=False)
                                    except OSError: continue
                                    records.append(row_for(child,s))
                                self.db.executemany("INSERT OR REPLACE INTO items VALUES(?,?,?,?,?,?,?,?,?,?)",
                                                    ((*r,stamp) for r in records))
                                self.db.commit()
                                for r in records:
                                    if (hidden or not hidden_path(r[0],root)) and (disk is None or mounts.mount(r[0])==disk): yield r
                        # Do not advertise a stable scan if the directory changed mid-walk.
                        with self.db:
                            self.db.execute("DELETE FROM items WHERE parent=? AND stamp!=?",(path,stamp))
                            if self.infer_key(fd) == key[:4]:
                                self.db.execute("INSERT OR REPLACE INTO dirs VALUES(?,?,?,?,?,?)",(path,*key))
                    elif yield_cached:
                        for r in self.db.execute("SELECT path,parent,folded,ext,mode,size,mtime,dev,ino FROM items WHERE parent=? ORDER BY path",(path,)):
                            if hidden or not hidden_path(r[0],root): yield r
                    if recursive:
                        more = self.db.execute("SELECT path FROM items WHERE parent=? AND mode & 61440 = 16384",(path,))
                        self.db.executemany("INSERT INTO frontier(path) VALUES(?)",
                          ((p,) for (p,) in more if (hidden or not hidden_path(p,root)) and mounts.allowed(p) and (disk is None or mounts.mount(p)==disk)))
                except (FileNotFoundError,PermissionError,NotADirectoryError):
                    pass
                finally:
                    os.close(fd)
                    self.db.commit()
    def seed(self,root,query,mounts,recursive,hidden,system,one_mount):
        """Serve the first indexed candidates before a new or competing walk."""
        root=norm(root); disk=mounts.mount(root)
        args=[]
        if query.names and not any(c in query.names[0] for c in "*?["):
            where="folded=?";args=[query.names[0]]
        elif query.ext:
            where="ext=?";args=[query.ext]
        else:
            return
        if recursive:
            prefix=root.rstrip(b"/")+b"/"
            where+=" AND path>=? AND path<?";args.extend((prefix,prefix[:-1]+b"0"))
        else:where+=" AND parent=?";args.append(root)
        sql="SELECT path,parent,folded,ext,mode,size,mtime,dev,ino FROM items WHERE "+where+" LIMIT 256"
        with Validator(mounts,roots=[root]) as valid:
            for row in self.db.execute(sql,args):
                path=row[0]
                if not hidden and hidden_path(path,root):continue
                if not system and (under(path,b"/nix/store") or
                    set(path[len(root.rstrip(b"/")):].split(b"/")[:-1]).intersection((b".cache",b"node_modules",b"target",b".git"))):continue
                if one_mount and mounts.mount(path)!=disk:continue
                hit=valid.match(row,query)
                if hit is not None:yield hit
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
        with Validator(mounts,roots=[root]) as validator:
            for row in self.db.execute(sql+" ORDER BY path",args):
                if not hidden and hidden_path(row[0],root): continue
                if (hit := validator.match(row,query)) is not None:
                    yield hit

class Validator:
    """Open parents through the current mount policy; never publish from a stale row."""
    def __init__(self,mounts,fresh=False,roots=None):
        self.mounts = mounts
        self.fresh = fresh
        self.roots = roots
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
        scope=next((r for r in (self.roots or ()) if under(path,r)),None)
        if self.roots is not None and scope is None: return None
        if not self.mounts.allowed(path): return None
        try:
            if self.fresh or self.parent != parent:
                self.__exit__()
                self.parent = None
                self.fd = self.mounts.readable_dir(parent,scope)
                self.parent = parent
            if self.fd is None: return None
            if not os.access(b".",os.R_OK|os.X_OK,dir_fd=self.fd,effective_ids=True): return None
            s = os.stat(os.path.basename(path),dir_fd=self.fd,follow_symlinks=False)
        except OSError: return None
        if (str(s.st_dev),str(s.st_ino)) != row[7:9]: return None
        rank = query.score(name,full,ext,s.st_mode,s.st_size,s.st_mtime_ns)
        if rank is None: return None
        if query.reads:
            from contents import matches
            if not matches(self.fd,os.path.basename(path),s,query.reads):return None
        return path,name,ext,s.st_mode,s.st_size,s.st_mtime_ns,rank,str(s.st_dev),str(s.st_ino)
