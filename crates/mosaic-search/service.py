#!/usr/bin/env python3
"""On-demand Mosaic search worker. Fixed JSON protocol, never starts with privileges."""
import argparse
import contextlib
import json
import os
import sqlite3
import sys
import time
from pathlib import Path
from catalog import Catalog,Validator,owned_file,private
from policy import Mounts,norm
from query import Query,display,kind_of

PAGE = 200
SORTS = {"relevance":"rank,name,path", "name":"name,path", "size":"size DESC,name,path",
         "date":"mtime DESC,name,path","type":"ext,name,path","location":"path"}
def emit(obj):
    print(json.dumps(obj,ensure_ascii=True,separators=(",",":")),flush=True)

def database(session,create=False):
    path = private(session) / "results.sqlite"
    if create:
        owned_file(path)
    elif not path.is_file():
        raise FileNotFoundError("no query session")
    db = sqlite3.connect(path,timeout=5)
    if create:
        db.execute("PRAGMA journal_mode=WAL")
        db.execute("PRAGMA synchronous=NORMAL")
        db.execute("PRAGMA cache_size=-2048")
        db.execute("PRAGMA max_page_count=262144")
        db.executescript("""DROP TABLE IF EXISTS hits; DROP TABLE IF EXISTS state;
            CREATE TABLE state(query TEXT, roots TEXT);
            CREATE TABLE hits(path BLOB PRIMARY KEY,name TEXT,ext TEXT,mode INTEGER,
               size INTEGER,mtime INTEGER,rank INTEGER,dev TEXT,ino TEXT);
            CREATE INDEX rank_idx ON hits(rank,name);
            CREATE INDEX name_idx ON hits(name);
            CREATE INDEX size_idx ON hits(size DESC,name);
            CREATE INDEX date_idx ON hits(mtime DESC,name);
            CREATE INDEX type_idx ON hits(ext,name);""")
    else:
        db.execute("PRAGMA query_only=ON")
    return db

def cache_home():
    base = os.environ.get("XDG_CACHE_HOME")
    if not base or not os.path.isabs(base):
        base = os.path.expanduser("~/.cache")
    return Path(base) / "mosaic" / "search"

def roots_for(scope,directory,chosen,mounts):
    start = norm(directory)
    if scope in ("folder","recursive"): roots = [start]
    elif scope == "home": roots = [norm(Path.home())]
    elif scope == "disk":
        disk = mounts.mount(start)
        if disk is None: raise ValueError("unavailable disk")
        roots = [disk]
    elif scope == "system": roots = [b"/"]
    else:
        if not chosen: raise ValueError("no selected locations")
        roots = [norm(p) for p in chosen]
    result = []
    for path in sorted(set(roots),key=len):
        if not mounts.allowed(path): raise ValueError("unavailable or excluded mount")
        if not any(path == r or path.startswith(r.rstrip(b"/")+b"/") for r in result):
            result.append(path)
    return result

def scan(args):
    # The catalog runs only as the interactive user; failures are visible.
    policy = Mounts()
    roots = roots_for(args.scope,args.root,args.location,policy)
    query = Query(args.query)
    os.nice(10)
    with contextlib.closing(database(args.session,True)) as db, contextlib.closing(Catalog(cache_home())) as cat:
        db.execute("INSERT INTO state VALUES(?,?)",(args.query,json.dumps([r.hex() for r in roots])))
        db.commit()
        checked = found = 0
        last = time.monotonic()
        first = None
        def report(done):
            db.commit()
            emit(dict(done=done,checked=checked,found=found))
        report(False)
        def add(hit):
            nonlocal first,found,last
            if db.execute("INSERT OR IGNORE INTO hits VALUES(?,?,?,?,?,?,?,?,?)",hit).rowcount:
                found+=1
                if first is None:
                    first=hit[0].hex()
                    report(False)
                    last=time.monotonic()
        for root in roots:
            version=None
            def seed():
                nonlocal version
                v=cat.db.execute("PRAGMA data_version").fetchone()[0]
                if v==version:return
                version=v
                options=(args.scope!="folder",args.hidden,args.system_files,args.scope=="disk")
                for hit in cat.seed(root,query,policy,*options):add(hit)
                if found:report(False)
            seed()
            with Validator(policy,roots=[root]) as valid:
                for row in cat.reconcile(root,policy,recursive=args.scope!="folder",hidden=args.hidden,
                          system=args.system_files,force=args.reindex,one_mount=args.scope=="disk",waiting=seed):
                    checked += 1
                    if (hit := valid.match(row,query)) is not None:add(hit)
                    if time.monotonic()-last > .15:
                        report(False)
                        last=time.monotonic()
        report(True)

def page(args):
    policy = Mounts()
    output = []
    with contextlib.closing(database(args.session)) as db:
        state=db.execute("SELECT query,roots FROM state").fetchone()
        if state is None: raise ValueError("search has not started yet")
        query=Query(state[0]); roots=[bytes.fromhex(r) for r in json.loads(state[1])]
        select="SELECT path,name,ext,mode,size,mtime,rank,dev,ino FROM hits "
        if args.action=="page":
            if not 0<=args.number<=2**31//PAGE:raise ValueError("page out of range")
            rows=db.execute(select+"ORDER BY "+SORTS[args.sort]+" LIMIT ? OFFSET ?",(PAGE,PAGE*args.number))
        elif args.action=="preview":
            rows=db.execute(select+"ORDER BY rank,name,path LIMIT ?",(PAGE,))
        else:
            if len(args.paths)>PAGE:raise ValueError("too many selections")
            rows=(row for h in args.paths for row in db.execute(select+"WHERE path=?",(bytes.fromhex(h),)))
        with Validator(policy,fresh=True,roots=roots) as valid:
            for path,name,ext,mode,size,mtime,_,dev,ino in rows:
                row=(path,os.path.dirname(path),name,ext,mode,size,mtime,dev,ino)
                hit=valid.match(row,query)
                if hit is None:continue
                _,_,_,mode,size,mtime,*_=hit
                output.append(dict(path=path.hex(),name=display(os.path.basename(path)),
                    kind=kind_of(mode,ext),size=size,modified=mtime//1_000_000_000,
                    disk=display(policy.mount(path) or b"")))
                if args.action=="preview":break
    emit({"rows":output})

def main():
    if os.geteuid() == 0: raise PermissionError("Mosaic search refuses to run as root")
    os.umask(0o077)
    parser = argparse.ArgumentParser()
    sub = parser.add_subparsers(dest="action",required=True)
    s = sub.add_parser("scan")
    s.add_argument("session")
    s.add_argument("scope",choices=("folder","recursive","disk","home","system","selected"))
    s.add_argument("root")
    s.add_argument("query")
    s.add_argument("--location",action="append",default=[])
    for flag in ("hidden","system-files","reindex"): s.add_argument("--"+flag,action="store_true")
    w = sub.add_parser("watch")
    w.add_argument("roots",nargs="+")
    w.add_argument("--hidden",action="store_true")
    w.add_argument("--system-files",action="store_true")
    p = sub.add_parser("page")
    p.add_argument("session")
    p.add_argument("number",type=int)
    p.add_argument("sort",choices=SORTS)
    ob=sub.add_parser("observe")
    ob.add_argument("scope",choices=("folder","recursive","disk","home","system","selected"));ob.add_argument("root")
    ob.add_argument("--location",action="append",default=[]);ob.add_argument("--hidden",action="store_true");ob.add_argument("--system-files",action="store_true")
    preview=sub.add_parser("preview");preview.add_argument("session")
    verify=sub.add_parser("verify");verify.add_argument("session");verify.add_argument("paths",nargs="+")
    args = parser.parse_args()
    if args.action in ("watch","observe"):
        from watcher import maintain
        import fcntl
        os.nice(10)
        scope=getattr(args,"scope","recursive")
        roots=args.roots if args.action=="watch" else roots_for(scope,args.root,args.location,Mounts())
        if any(norm(p)==b"/" for p in roots) or scope not in ("folder","recursive","selected"):
            raise ValueError("Monitor explicit subdirectories only, not a whole system or disk")
        with contextlib.closing(Catalog(cache_home())) as cat:
            lease=cat.home/"monitor.lock";owned_file(lease)
            with open(lease,"rb") as lock:
                try:fcntl.flock(lock.fileno(),fcntl.LOCK_EX|fcntl.LOCK_NB)
                except BlockingIOError:raise ValueError("A Mosaic search monitor is already running") from None
                maintain(cat,roots,args.hidden,args.system_files,emit,scope)
    else:
        (scan if args.action == "scan" else page)(args)

if __name__ == "__main__":
    try: main()
    except (OSError,ValueError,sqlite3.Error) as exc:
        # Never tell the UI that a denied/failed scan completed successfully.
        print(str(exc),file=sys.stderr)
        sys.exit(2)
