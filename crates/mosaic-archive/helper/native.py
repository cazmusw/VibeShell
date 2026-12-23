"""Small typed adapter to the packaged libarchive ABI. No codec or crypto implementation."""
import ctypes as C
import os

class Failure(Exception):
    """Only these fixed codes cross the worker boundary."""
    def __init__(self, code="invalid-or-unsupported"):
        super().__init__(code)
        self.code = code

P, S, U, I, L, LL = C.c_void_p, C.c_char_p, C.c_uint, C.c_int, C.c_long, C.c_int64
lib = C.CDLL(os.environ["MOSAIC_LIBARCHIVE"])

def bind(name, result, *args):
    f = getattr(lib, "archive_" + name)
    f.argtypes = args
    f.restype = result
    return f

read_new = bind("read_new", P)
write_new = bind("write_new", P)
read_free = bind("read_free", I, P)
write_free = bind("write_free", I, P)
version = bind("version_string", S)
err = bind("error_string", S, P)

def ok(ret, archive=None):
    if ret != 0:
        msg = (err(archive) or b"").lower() if archive else b""
        if b"passphrase" in msg or b"password" in msg:
            raise Failure("password-required-or-incorrect")
        if b"encrypt" in msg and b"support" in msg:
            raise Failure("unsupported-encryption")
        raise Failure()
    return ret

read_open = bind("read_open_filename", I, P, S, C.c_size_t)
read_volumes = bind("read_open_filenames", I, P, C.POINTER(S), C.c_size_t)
read_header = bind("read_next_header", I, P, C.POINTER(P))
read_data = bind("read_data", C.c_ssize_t, P, P, C.c_size_t)
read_skip = bind("read_data_skip", I, P)
read_password = bind("read_add_passphrase", I, P, S)
read_close = bind("read_close", I, P)
format_name = bind("format_name", S, P)
format_id = bind("format", I, P)
filter_name = bind("filter_name", S, P, I)
filter_count = bind("filter_count", I, P)
write_open = bind("write_open_filename", I, P, S)
write_password = bind("write_set_passphrase", I, P, S)
write_fmt_option = bind("write_set_format_option", I, P, S, S, S)
write_filter_option = bind("write_set_filter_option", I, P, S, S, S)
write_header = bind("write_header", I, P, P)
write_data = bind("write_data", C.c_ssize_t, P, S, C.c_size_t)
write_finish = bind("write_finish_entry", I, P)
write_close = bind("write_close", I, P)
set_block = bind("write_set_bytes_per_block", I, P, I)
set_last_block = bind("write_set_bytes_in_last_block", I, P, I)
entry_new = bind("entry_new", P)
entry_free = bind("entry_free", None, P)
copy_name = bind("entry_copy_pathname", None, P, S)
set_filetype = bind("entry_set_filetype", None, P, U)
set_perm = bind("entry_set_perm", None, P, U)
set_size = bind("entry_set_size", None, P, LL)
set_mtime = bind("entry_set_mtime", None, P, L, L)
pathname = bind("entry_pathname_utf8", S, P)
hardlink = bind("entry_hardlink", S, P)
mode = bind("entry_mode", U, P)
filetype = bind("entry_filetype", U, P)
uname = bind("entry_uname_utf8", S, P)
encrypted = bind("entry_is_encrypted", I, P)
values = {k: (bind("entry_"+k+"_is_set", I, P), bind("entry_"+k, typ, P))
          for k,typ in (("size",LL),("mtime",L),("birthtime",L))}

def field(e, key):
    has, get = values[key]
    return int(get(e)) if has(e) else None

FORMATS = ("7zip","ar","cab","cpio","iso9660","lha","rar","rar5","tar","xar","zip","warc")
FILTERS = ("none","gzip","bzip2","xz","zstd","lz4","lzma","lzip","compress","rpm")
SINGLE = (b"\x1f\x8b",b"BZh",b"\xfd7zXZ\x00",b"\x28\xb5\x2f\xfd",b"\x04\x22\x4d\x18",b"LZIP",b"\x1f\x9d")

def support(a, stem, names):
    for name in names:
        try:
            bind(stem+name,I,P)(a)
        except AttributeError:
            pass

def text(v):
    return v.decode("utf-8","strict") if v is not None else None
