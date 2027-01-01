"""One private job per process. stdin JSON only; stdout bounded frames; stderr unused."""
import errno
import json
import os
import struct
import sys
import tempfile
from pathlib import Path
import native
import reader
import rar_volume
import writer
import zip_edit
import seven
import zip_comment

def emit(tag,payload):
    if not isinstance(payload,bytes):
        payload=json.dumps(payload,ensure_ascii=False,separators=(",",":")).encode()
    if len(payload)>131072:raise native.Failure("frame-limit")
    out=sys.stdout.buffer
    out.write(tag.encode()+struct.pack(">I",len(payload)));out.write(payload)

def seven_parts(paths,tmp):
    # These are worker-generated links to already pinned inputs, never archive member paths.
    for index,path in enumerate(paths,1):
        (Path(tmp)/f"set.7z.{index:03}").symlink_to(path)
    return str(Path(tmp)/"set.7z.001")

def run(job,root="/inputs",dest="/output/archive"):
    op=job["op"];count=job["inputs"]
    if type(count)!=int or not 1<=count<=2048:raise native.Failure("invalid-input")
    paths=[str(Path(root)/str(i)) for i in range(count)]
    pw=job.get("password")
    if pw is not None:
        if not isinstance(pw,str) or not pw or "\x00" in pw or len(pw.encode())>4096:raise native.Failure("invalid-password")
        pw=pw.encode()
    if op in ("list", "visit", "test", "index") and rar_volume.needs_next(paths[-1]):
        raise native.Failure("missing-volume")
    if op in ("list","visit","test"):
        path=paths[0];multi=len(paths)>1
        with open(path,"rb") as f:magic=f.read(8)
        is7z=magic.startswith(b"7z\xbc\xaf\x27\x1c")
        if multi and not (magic.startswith(b"Rar!\x1a\x07") or is7z):raise native.Failure("unsupported-format")
        eligible=[]
        def output(kind,data):
            if kind=="A" and op=="list":
                data={**data,"editable":eligible==[True] and not extended}
            if op!="test" or kind!="D":emit(kind,data)
        extended=next((fmt for signature,fmt in [(b"MSWIM\x00","WIM"),(b"\x60\xea","ARJ")] if magic.startswith(signature)),None)
        if is7z and pw:extended="7-Zip"
        info=None
        if magic.startswith(b"PK") and not multi:
            info=reader.extra_zip(path,(lambda z: eligible.append(zip_edit.supported_archive(z))) if op=="list" else None)
            if info and any(v.compress_type==9 for v in info.values()):extended="ZIP (Deflate64)"
            elif pw and seven.available() and info and any(v.compress_type==99 for v in info.values()):extended="ZIP (AES)"
        if op=="list" and magic.startswith(b"PK") and not multi:
            comment=zip_comment.read(path)
            if comment is not None:emit("C",comment)
        if extended:
            with tempfile.TemporaryDirectory(prefix="volumes-",dir="/tmp") as tmp:
                seven.walk(seven_parts(paths,tmp) if multi else path,pw,job.get("selected"),op,output,extended)
        else:
            reader.walk(paths if multi else path,pw,job.get("selected"),op!="list",output,zip_extra=info)
    elif op=="index":
        import paged
        paged.build(paths,dest,pw,emit)
    elif op=="index_page":
        if len(paths)!=1 or pw:raise native.Failure("invalid-input")
        import paged
        paged.page(paths[0],job.get("cursor"),job.get("query"),job.get("limit"),emit)
    elif op=="rar_repair":
        if count!=1 or pw:raise native.Failure("unsupported-option")
        import rar_writer
        rar_writer.repair(paths[0],dest,emit)
    elif op=="create":
        opts=job["options"];comment=opts.get("comment")
        if opts.get("recovery_percent") is not None and opts.get("format")!="rar":
            raise native.Failure("unsupported-option")
        if comment is not None:
            if opts.get("format")!="zip":raise native.Failure("unsupported-option")
            zip_comment.encode(comment)
        writer.create(paths,job["names"],dest,opts,pw,emit)
        if comment is not None:zip_comment.set_comment(dest,comment)
    elif op=="plan_drop":
        import zipfile, drop_review
        zip_edit.require_editable(paths[0])
        with zipfile.ZipFile(paths[0]) as z:drop_review.preview(z,paths[1:],job['names'],job['prefix'],emit)
    elif op=="plan_sync":
        zip_edit.require_editable(paths[0]); zip_edit.plan(paths[0],paths[1:],job["names"],emit)
    elif op=="update":
        if pw:raise native.Failure("unsupported-encryption")
        zip_edit.require_editable(paths[0])
        change=job["change"]
        if change.get("action")=="set_comment":
            if len(paths)!=1:raise native.Failure("invalid-input")
            zip_comment.copy_edit(paths[0],dest,change.get("comment"),emit)
        else:zip_edit.update(paths[0],dest,paths[1:],job["names"],change,emit)
        # Never signal readiness to replace an original until the separate product
        # has been reopened and the decoder has consumed and verified all data.
        reader.walk(dest,None,None,True,lambda _tag,_data:None)
    else:raise native.Failure("invalid-request")
    emit("Z",b"")
if __name__=="__main__":
    try:
        raw=sys.stdin.buffer.read(1_048_577)
        if len(raw)>1_048_576:raise native.Failure("request-limit")
        run(json.loads(raw))
    except native.Failure as exc:emit("!",exc.code.encode());sys.exit(2)
    except (MemoryError,OverflowError):emit("!",b"resource-limit");sys.exit(2)
    except (BrokenPipeError,KeyboardInterrupt):sys.exit(2)
    except OSError as exc:
        code={errno.ENOSPC:b"no-space",errno.EDQUOT:b"no-space",errno.EFBIG:b"data-limit",errno.ENOMEM:b"resource-limit",
              errno.EACCES:b"permission-denied",errno.EPERM:b"permission-denied"}.get(exc.errno,b"io-failed")
        emit("!",code);sys.exit(2)
    except Exception:emit("!",b"incomplete-or-invalid");sys.exit(2)
