"""Bounded archive-level ZIP comment access; only EOCD bytes change."""
import os
import struct
import zipfile
import native as n
from reader import CHUNK, MAX_ENTRIES
from writer import Progress, safe_name


def encode(comment):
    if not isinstance(comment,str):raise n.Failure("unsupported-option")
    data=comment.encode("utf-8")
    if len(data)>65535 or b"PK\x05\x06" in data:raise n.Failure("unsupported-option")
    return data


def end(f):
    size=os.fstat(f.fileno()).st_size
    if size<22:raise n.Failure("unsupported-edit")
    f.seek(max(0,size-65557));tail=f.read(65557)
    i=tail.rfind(b"PK\x05\x06")
    if i<0 or len(tail)-i<22 or struct.unpack_from("<H",tail,i+20)[0]!=len(tail)-i-22:
        raise n.Failure("unsupported-edit")
    if struct.unpack_from("<HH",tail,i+4)!=(0,0):raise n.Failure("unsupported-edit")
    return size-len(tail)+i,tail[i+22:]


def read(path):
    try:
        with open(path,"rb") as f:
            record=zipfile._EndRecData(f)
            if not record or record[zipfile._ECD_ENTRIES_TOTAL]>MAX_ENTRIES or record[zipfile._ECD_SIZE]>32<<20:return None
            _,comment=end(f)
        return comment
    except (OSError,ValueError,RuntimeError,zipfile.BadZipFile,n.Failure):return None


def set_comment(path,comment):
    data=encode(comment)
    with open(path,"r+b") as f:
        pos,_=end(f);f.seek(pos+20);f.write(struct.pack("<H",len(data)));f.write(data);f.truncate()


def copy_edit(src,dst,comment,emit):
    encode(comment)
    with open(src,"rb") as f:
        record=zipfile._EndRecData(f)
        if not record or record[zipfile._ECD_ENTRIES_TOTAL]>MAX_ENTRIES or record[zipfile._ECD_SIZE]>32<<20:raise n.Failure("unsupported-edit")
        end(f)
    with zipfile.ZipFile(src) as z:
        keys=set()
        for item in z.infolist():
            key=safe_name(item.filename)
            if key in keys or item.orig_filename!=item.filename or item.flag_bits&1 or item.compress_type not in (0,8,12,14) or ((item.external_attr>>16)&0o170000) not in (0,0o100000,0o040000):raise n.Failure("unsupported-edit")
            keys.add(key)
    progress=Progress(emit)
    with open(src,"rb") as source,open(dst,"wb") as target:
        while data:=source.read(CHUNK):progress.add(len(data));target.write(data)
    set_comment(dst,comment);progress.flush()
