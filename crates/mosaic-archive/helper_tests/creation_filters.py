"""Real ZIP fixtures for the create dialog's member selection (no personal files)."""
from pathlib import Path
import tempfile
import zipfile
import os
from classic import run


def test_filters():
    with tempfile.TemporaryDirectory() as work:
        root = Path(work) / "in"; root.mkdir()
        top = root / "0"; top.mkdir()
        for name in ("notes/a.txt", "notes/skip.txt", "notes/b.bin",
                     "other/c.txt", "old.txt", "notes/d.txt~"):
            p = top / name
            p.parent.mkdir(exist_ok=True)
            p.write_text(name)
            os.utime(p, (10 if name == "old.txt" else 1700000000,) * 2)
        out = Path(work) / "out.zip"; out.touch()
        run(root, out, dict(op="create", inputs=1, names=["report"],
            options=dict(format="zip", selection=dict(
                include=["*.txt", "*.txt~"], exclude=["*/skip.txt"], skip_temporary=True,
                modified_from=1600000000, modified_through=1800000000,
                flat=True))))
        with zipfile.ZipFile(out) as z:
            assert set(z.namelist()) == {"a.txt", "c.txt"}, z.namelist()
            assert z.read("a.txt") == b"notes/a.txt"
            assert z.read("c.txt") == b"other/c.txt"
            assert z.testzip() is None


if __name__ == "__main__":
    test_filters()
    print("Creation selection roundtrip PASS")

def test_update_verifies_staged_archive():
    import native
    with tempfile.TemporaryDirectory() as work:
        root = Path(work) / "in"; root.mkdir()
        original = root / "0"
        with zipfile.ZipFile(original, "w", compression=zipfile.ZIP_STORED) as z:
            z.writestr("data", b"tested-data")
        original.write_bytes(original.read_bytes().replace(b"tested-data", b"missed-data"))
        before = original.read_bytes()
        dest = Path(work) / "stage"; dest.touch()
        try:
            run(root, dest, dict(op="update", inputs=1, names=[],
                change=dict(action="set_comment", comment="hello")))
        except native.Failure as exc:
            assert exc.code in ("zip-crc-failure", "incomplete-or-invalid", "invalid-or-unsupported"), exc.code
        else:
            raise AssertionError("an invalid staged ZIP was reported ready for publication")
        assert original.read_bytes() == before


if __name__ == "__main__":
    test_update_verifies_staged_archive()
    print("Stage verification before update publication PASS")

def test_duplicate_display_metadata_is_never_borrowed():
    import warnings
    with tempfile.TemporaryDirectory() as work:
        root=Path(work)/"in";root.mkdir(); source=root/"0"
        with warnings.catch_warnings(), zipfile.ZipFile(source,"w") as archive:
            warnings.simplefilter("ignore", UserWarning)
            archive.writestr("same", b"first")
            archive.writestr("same", b"later")
        rows=[v for t,v in run(root, Path(work)/"unused",dict(op="list",inputs=1)) if t=="E"]
        assert len(rows)==2
        assert all(r["crc32"] is None and r["compressed"] is None for r in rows), rows


if __name__=="__main__":
    test_duplicate_display_metadata_is_never_borrowed()
    print("Duplicate ZIP names do not borrow metadata PASS")
