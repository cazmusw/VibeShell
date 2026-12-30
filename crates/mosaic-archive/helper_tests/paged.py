"""Generated archives only: paginated index boundaries, query identity and cache limits."""
import os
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
        info=run(root,db,dict(op="index",inputs=1))
        assert next(v["count"] for k,v in info if k=="A")==count
        assert db.stat().st_size <= 256 << 20
        db.replace(source)
        frames=run(root,db,dict(op="index_page",inputs=1,cursor=512,query="",limit=256))
        rows=[v for k,v in frames if k=="E"]
        assert [x["id"] for x in rows]==list(range(512,768)), [x["id"] for x in rows]
        assert next(v for k,v in frames if k=="A")["next"]==768
        frames=run(root,db,dict(op="index_page",inputs=1,cursor=0,query=f"{count-1:06}.txt",limit=50))
        assert [v["id"] for k,v in frames if k=="E"]==[count-1]
        assert next(v for k,v in frames if k=="A")["next"] is None
        print(f"SQLite index build and bounded 256-row page/keyset filter PASS: {count} entries, {source.stat().st_size} bytes")


if __name__=="__main__":
    main()
