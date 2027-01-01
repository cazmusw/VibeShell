"""Contract checks plus real roundtrip only if an official RAR executable was supplied."""
from pathlib import Path
import os
import tempfile
from classic import run
import native
import rar_writer


def main():
    assert rar_writer.switches(dict(format="rar", level=3, solid=True, threads=2, recovery_percent=5)) == ["-m3", "-mt2", "-s", "-rr5"]
    with tempfile.TemporaryDirectory() as work:
        root=Path(work)/"in";root.mkdir();(root/"0").write_bytes(b"sample contents")
        output=Path(work)/"test.rar";output.touch()
        job=dict(op="create", inputs=1, names=["тест.txt"],
                 options=dict(format="rar", level=3, recovery_percent=2))
        if not rar_writer.available():
            try: run(root,output,job)
            except native.Failure as e: assert e.code=="rar-unavailable", e.code
            else: raise AssertionError("unavailable RAR writer accepted")
            assert output.read_bytes()==b""
            try: run(root,output,dict(op="rar_repair",inputs=1))
            except native.Failure as e: assert e.code=="rar-unavailable", e.code
            else: raise AssertionError("unavailable RAR repair accepted")
            assert (root/"0").read_bytes()==b"sample contents" and output.read_bytes()==b""
            print("RAR option validation / disabled path PASS; real RAR CLI NOT CONFIGURED")
        else:
            run(root,output,job)
            assert output.read_bytes().startswith(b"Rar!\x1a\x07\x01\x00")
            (root/"0").write_bytes(output.read_bytes())
            frames=run(root,output,dict(op="visit", inputs=1))
            assert [(e["path"],e["size"]) for t,e in frames if t=="E"]==[("тест.txt",15)]
            assert b"".join(v for t,v in frames if t=="D")==b"sample contents"
            print("Official RAR create + test + independent libarchive roundtrip PASS")


if __name__=="__main__":
    main()

def manifest_tests():
    import hashlib
    for extra in ("unexpected", "d"):
        check=rar_writer.Manifest({"d/a":hashlib.sha256(b"a").digest()}, {"empty"})
        check.frame("E", {"path":"d/","kind":"directory"});check.frame("F",b"")
        try:check.frame("E",{"path":extra,"kind":"directory"})
        except native.Failure: pass
        else: raise AssertionError("extra or duplicate directory accepted")
    check=rar_writer.Manifest({"d/a":hashlib.sha256(b"a").digest()}, {"empty"})
    for p,k in [("d","directory"),("empty","directory"),("d/a","file")]:
        check.frame("E",dict(path=p,kind=k))
        if k=="file":check.frame("D",b"a")
        check.frame("F",b"")
    check.finish()
    print("RAR manifest explicit, implied, unexpected and duplicate directories PASS")

if __name__=="__main__":
    manifest_tests()
