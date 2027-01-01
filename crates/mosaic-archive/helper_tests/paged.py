"""Generated archives only: paginated index boundaries, query identity and cache limits."""
import os
import resource
import shutil
import time
from pathlib import Path
import tempfile
import zipfile
from classic import run


def main():
    count = int(os.environ.get("MOSAIC_TEST_PAGE_COUNT", "1029"))
    assert 1029 <= count <= 230000
    with tempfile.TemporaryDirectory() as work:
        root=Path(work)/"in";root.mkdir();source=root/"0";db=Path(work)/"index";db.touch()
        with zipfile.ZipFile(source,"w",compression=zipfile.ZIP_STORED) as z:
            for n in range(count):
                z.writestr(f"dir/entry-{n:06}.txt", b"")
        start=time.monotonic(); free_before=shutil.disk_usage(root).free
        info=run(root,db,dict(op="index",inputs=1))
        built=time.monotonic()
        assert next(v["count"] for k,v in info if k=="A")==count
        assert db.stat().st_size <= 256 << 20
        db.replace(source)
        first=run(root,db,dict(op="index_page",inputs=1,cursor=0,query="",limit=1))
        first_done=time.monotonic()
        assert [row["id"] for kind,row in first if kind=="E"]==[0]
        no_match_start=time.monotonic()
        empty=run(root,db,dict(op="index_page",inputs=1,cursor=0,query="absent-in-generated-corpus",limit=256))
        no_match=time.monotonic()-no_match_start
        assert [row for kind,row in empty if kind=="E"]==[] and next(row["next"] for kind,row in empty if kind=="A") is None
        frames=run(root,db,dict(op="index_page",inputs=1,cursor=512,query="",limit=256))
        rows=[v for k,v in frames if k=="E"]
        assert [x["id"] for x in rows]==list(range(512,768)), [x["id"] for x in rows]
        assert next(v for k,v in frames if k=="A")["next"]==768
        frames=run(root,db,dict(op="index_page",inputs=1,cursor=0,query=f"{count-1:06}.txt",limit=50))
        assert [v["id"] for k,v in frames if k=="E"]==[count-1]
        assert next(v for k,v in frames if k=="A")["next"] is None
        print(f"build_s={built-start:.3f} first_indexed_row_s={first_done-start:.3f} no_match_s={no_match:.3f} harness_peak_rss_KiB={resource.getrusage(resource.RUSAGE_SELF).ru_maxrss} free_before_bytes={free_before}")
        print(f"SQLite index build and bounded 256-row page/keyset filter PASS: {count} entries, {source.stat().st_size} bytes")


if __name__=="__main__":
    main()
