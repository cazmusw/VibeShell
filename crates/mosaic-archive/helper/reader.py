"""Read numbered entries and bounded data; never use archive_read_extract on a filesystem."""
import ctypes as C
import os
import re
import stat
import zipfile
import native as n

MAX_ENTRIES = 200_000
MAX_NAME = 8192
MAX_META = 80 << 20
MAX_STREAM = 16 << 30
CHUNK = 64 << 10
ZIP_METHODS = {0:"Store",8:"Deflate",9:"Deflate64",12:"BZIP2",14:"LZMA",93:"Zstandard",98:"PPMd"}

def extra_zip(path, assess=None, *, metadata=True):
    # Optional central-directory properties from Python's mature ZIP implementation. Bound the
    # input and native count first; do not allocate an enormous central directory for a listing.
    try:
        with open(path,"rb") as f:
            end=zipfile._EndRecData(f)
            if not end or end[zipfile._ECD_ENTRIES_TOTAL]>MAX_ENTRIES or end[zipfile._ECD_SIZE]>32<<20:
                return None
        with zipfile.ZipFile(path) as archive:
            if assess is not None: assess(archive)
            if not metadata: return None
            unique={};duplicate=set()
            for item in archive.infolist():
                key=item.filename
                if key in duplicate:continue
                if key in unique:
                    del unique[key];duplicate.add(key)
                else:unique[key]=item
            return unique
    except (OSError,ValueError,RuntimeError,zipfile.BadZipFile,NotImplementedError):
        return None

def physical(e):
    if n.hardlink(e) is not None: return "hardlink"
    return {stat.S_IFREG:"file",stat.S_IFDIR:"directory",stat.S_IFLNK:"symlink"}.get(n.filetype(e),"special")

def walk(path, password, selected, visit, emit, budget=MAX_STREAM, zip_extra=None, entry_limit=MAX_ENTRIES, meta_limit=MAX_META):
    volumes=path if isinstance(path,list) else None
    if volumes:path=volumes[0]
    with open(path,"rb") as f: magic=f.read(8)
    a=n.read_new()
    if not a: raise n.Failure("memory-limit")
    size_seen=meta=number=0
    picked=None if selected is None else set(selected)
    if picked is not None and (len(picked)!=len(selected) or any(type(i)!=int or i<0 for i in picked)):
        raise n.Failure("invalid-selection")
    found=set()
    zextra=None; fmt=None; filters=[]
    try:
        n.support(a,"read_support_format_",n.FORMATS)
        n.support(a,"read_support_filter_",n.FILTERS)
        if any(magic.startswith(x) for x in n.SINGLE):n.support(a,"read_support_format_",["raw"])
        if password: n.ok(n.read_password(a,password),a)
        if volumes:
            enc=[os.fsencode(p) for p in volumes]
            cpaths=(C.c_char_p*(len(enc)+1))(*enc,None);n.ok(n.read_volumes(a,cpaths,CHUNK),a)
        else:n.ok(n.read_open(a,os.fsencode(path),CHUNK),a)
        buf=C.create_string_buffer(CHUNK)
        while True:
            e=n.P()
            status=n.read_header(a,C.byref(e))
            if fmt is None:
                fmt=n.text(n.format_name(a)) or "Unknown"
                filters=[n.text(n.filter_name(a,i)) for i in range(n.filter_count(a)) if n.filter_name(a,i) not in (None,b"none")]
                if n.format_id(a)&0xff0000==0x50000:zextra=zip_extra if zip_extra is not None else extra_zip(path)
            if status==1: break
            n.ok(status,a)
            if number>=entry_limit: raise n.Failure("entry-limit")
            name=n.text(n.pathname(e))
            if not name or len(name.encode())>MAX_NAME: raise n.Failure("invalid-member-name")
            meta+=len(name.encode())+128
            if meta>meta_limit: raise n.Failure("metadata-limit")
            kind=physical(e); size=n.field(e,"size")
            zi=zextra.get(name) if zextra is not None else None
            if zi and zi.file_size!=size: zi=None
            encrypt=bool(n.encrypted(e)) if any(x in fmt.lower() for x in ("zip","rar","7-zip","7zip")) else None
            record=dict(id=number,path=name,kind=kind,size=size,compressed=zi.compress_size if zi else None,
                        modified=n.field(e,"mtime"),created=n.field(e,"birthtime"),mode=n.mode(e) or None,
                        owner=n.text(n.uname(e)),encrypted=encrypt,
                        crc32=zi.CRC if zi and zi.compress_type!=99 else None,method=ZIP_METHODS.get(zi.compress_type) if zi else None,
                        comment=zi.comment[:2048].decode("utf-8","replace") if zi and zi.comment else None)
            chosen=picked is None or number in picked
            if chosen:
                if picked is not None:found.add(number)
                emit("E",record)
            if visit and chosen and kind=="file":
                total=0
                while True:
                    count=n.read_data(a,buf,CHUNK)
                    if count<0:
                        if fmt.startswith("ZIP") and encrypt is False and re.fullmatch(rb"ZIP bad CRC: 0x[0-9a-f]+ should be 0x[0-9a-f]+",n.err(a) or b""):
                            raise n.Failure("zip-crc-failure")
                        n.ok(count,a)
                    if count==0:break
                    total+=count;size_seen+=count
                    if size_seen>budget or (size is not None and total>size):raise n.Failure("data-limit")
                    emit("D",buf.raw[:count])
                if size is not None and total!=size: raise n.Failure("incomplete-data")
            else:n.ok(n.read_skip(a),a)
            if chosen:emit("F",b"")
            number+=1
        if picked is not None and found!=picked:raise n.Failure("selection-changed")
        n.ok(n.read_close(a),a)
        emit("A",{"format":fmt,"filters":filters,"count":number})
    finally:n.read_free(a)
