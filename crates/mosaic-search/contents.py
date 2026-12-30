"""Opt-in bounded predicates. No extraction, clipboard, network or content cache."""
import io
import os
import stat
import struct
import zipfile
from query import fold

TEXT_LIMIT=1<<20
ZIP_LIMIT=2<<20

def member_names(raw):
    # Check single-volume EOCD and its bounded directory before asking ZipFile
    # to instantiate members. Never decompress any user data.
    start=raw.rfind(b"PK\x05\x06",max(0,len(raw)-65557))
    if start<0 or len(raw)-start<22:return ()
    disk,cd_disk,on_disk,count,size,offset,comment=struct.unpack_from("<HHHHIIH",raw,start+4)
    if disk or cd_disk or count!=on_disk or count>2048 or size>256*1024 or start+22+comment!=len(raw) or offset+size!=start:
        return ()
    # Validate actual entry boundaries; never trust the declared count alone.
    pos=offset
    for _ in range(count):
        if pos+46>start or raw[pos:pos+4]!=b"PK\x01\x02":return ()
        n,x,c=struct.unpack_from("<HHH",raw,pos+28)
        pos+=46+n+x+c
    if pos!=start:return ()
    try:
        with zipfile.ZipFile(io.BytesIO(raw)) as z:return tuple(fold(x.filename) for x in z.infolist())
    except (OSError,ValueError,zipfile.BadZipFile,UnicodeError):return ()

def matches(directory,name,expected,filters):
    if not stat.S_ISREG(expected.st_mode):return False
    mode={key for key,_ in filters}
    if "archive" in mode and not name.lower().endswith(b".zip"):return False
    limit=TEXT_LIMIT if "content" in mode else ZIP_LIMIT
    if expected.st_size>limit:return False
    try:
        fd=os.open(name,os.O_RDONLY|os.O_NOFOLLOW|os.O_NONBLOCK,dir_fd=directory)
        with os.fdopen(fd,"rb") as stream:
            actual=os.fstat(fd)
            if not stat.S_ISREG(actual.st_mode) or (actual.st_dev,actual.st_ino)!=(expected.st_dev,expected.st_ino):
                return False
            raw=stream.read(limit+1)
    except OSError:return False
    if len(raw)>limit:return False
    text=""
    if "content" in mode:
        if b"\0" in raw:return False
        try:text=fold(raw.decode("utf-8-sig"))
        except UnicodeError:return False
    names=member_names(raw) if "archive" in mode else ()
    return all(value in text if key=="content" else any(value in n for n in names)
               for key,value in filters)
