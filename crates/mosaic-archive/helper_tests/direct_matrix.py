"""Direct codec tests on synthetic data and four hash-pinned positive upstream RAR cases.
This is not a test of the packaged bubblewrap worker. No registry or personal archive is read.
"""
from pathlib import Path
import tempfile
import zipfile
import io
import sys
import hashlib
import json
from classic import run
import packaged


def main():
    with tempfile.TemporaryDirectory() as temp:
        d=Path(temp);root=d/"in";root.mkdir();out=d/"out";out.touch()
        nested=io.BytesIO()
        with zipfile.ZipFile(nested,"w") as z:z.writestr("note.txt","данные")
        sample=nested.getvalue()
        for fmt in ("zip","seven_zip","tar","tar_gz","tar_xz","tar_zst","tar_bz2","tar_lz4"):
            (root/"0").write_bytes(sample)
            run(root,out,dict(op="create", inputs=1, names=["вложенный.zip"],options={"format":fmt}))
            (root/"0").write_bytes(out.read_bytes())
            frames=run(root,out,dict(op="visit",inputs=1))
            payload=b"".join(v for k,v in frames if k=="D")
            assert payload==sample
            with zipfile.ZipFile(io.BytesIO(payload)) as z: assert z.read("note.txt").decode()=="данные"
            run(root,out,dict(op="test",inputs=1))
            print(fmt,"PASS")
        (root/"0").write_bytes(sample)
        # Only a synthetic known password, explicitly supplied at creation and reading.
        secret="archive-fixture"
        run(root,out,dict(op="create", inputs=1,names=["data"],options={"format":"zip"},password=secret))
        (root/"0").write_bytes(out.read_bytes())
        frames=run(root,out,dict(op="visit",inputs=1,password=secret))
        assert b"".join(v for k,v in frames if k=="D")==sample
        print("known-password ZIP PASS")
        if len(sys.argv)>1:
            def direct(_worker, sources, job, target=None):
                for i,p in enumerate(sources):(root/str(i)).write_bytes(p.read_bytes())
                frames=run(root,target or out,dict(job,inputs=len(sources)))
                return [(k,json.dumps(v).encode() if k=="E" else v) for k,v in frames],None
            original=packaged.run
            try:
                packaged.run=direct
                packaged.rar(None,d,Path(sys.argv[1]))
            finally:packaged.run=original

if __name__=="__main__":main()
