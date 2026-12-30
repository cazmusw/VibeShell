"""Private, read-only-on-reopen SQLite header index for the separate large-archive view."""
import json
import os
from pathlib import Path
import sqlite3

import native
import reader

BYTES = 256 << 20
ROWS = 2_000_000
PAGE = 256


def build(paths, dest, password, emit):
    if os.stat(dest).st_size != 0:
        raise native.Failure("invalid-input")
    # Read only headers. No auxiliary full central-directory ZipInfo map or extracted bytes.
    size = 0
    summary = None
    con = sqlite3.connect(dest)
    try:
        con.execute("PRAGMA page_size=4096")
        con.execute("PRAGMA max_page_count=65536")
        con.execute("PRAGMA journal_mode=MEMORY")
        con.execute("PRAGMA temp_store=MEMORY")
        con.execute("PRAGMA cache_size=-4096")
        con.execute("CREATE TABLE entry(id INTEGER PRIMARY KEY, path TEXT NOT NULL, attrs TEXT NOT NULL)")
        def record(tag, row):
            nonlocal size, summary
            if tag == "E":
                info = {k:v for k,v in row.items() if k not in ("path","id") and v is not None}
                attrs = json.dumps(info,ensure_ascii=False,separators=(",",":"))
                size += len(row["path"].encode()) + len(attrs.encode())
                if size > BYTES: raise native.Failure("metadata-limit")
                con.execute("INSERT INTO entry VALUES(?,?,?)",(row["id"],row["path"],attrs))
                if (row["id"]+1)%1024==0:
                    con.commit()
                    emit("P",row["id"]+1)
            elif tag == "A":
                summary=row
        reader.walk(paths if len(paths)>1 else paths[0],password,None,False,record,
                    zip_extra={},entry_limit=ROWS,meta_limit=BYTES)
        if summary is None:raise native.Failure("incomplete-data")
        con.commit()
        emit("A",summary)
    except sqlite3.DatabaseError as e:
        if getattr(e,"sqlite_errorcode",None)==sqlite3.SQLITE_FULL:raise native.Failure("metadata-limit")
        raise native.Failure("index-io") from None
    finally:
        con.close()


def page(path,cursor,needle,limit,emit):
    if (type(cursor) is not int or not 0<=cursor<=ROWS or
        type(limit) is not int or not 1<=limit<=PAGE or
        not isinstance(needle,str) or len(needle.encode())>1024 or
        os.stat(path).st_size>BYTES):
        raise native.Failure("invalid-request")
    con=sqlite3.connect(Path(path).as_uri()+"?mode=ro&immutable=1",uri=True)
    try:
        con.execute("PRAGMA trusted_schema=OFF")
        con.execute("PRAGMA query_only=ON")
        con.execute("PRAGMA cache_size=-4096")
        if con.execute("SELECT type FROM sqlite_master WHERE name='entry'").fetchone()!=("table",):
            raise native.Failure("invalid-index")
        rows=con.execute("SELECT id,path,attrs FROM entry WHERE id>=? AND instr(path,?)>0 ORDER BY id LIMIT ?",
                         (cursor,needle,limit+1))
        nxt=None
        for n,(number,name,attrs) in enumerate(rows):
            if n==limit:
                nxt=number
                break
            if len(attrs.encode())>32768 or len(name.encode())>reader.MAX_NAME:raise native.Failure("metadata-limit")
            emit("E",{**json.loads(attrs),"id":number,"path":name})
        emit("A",{"next":nxt})
    finally:
        con.close()
