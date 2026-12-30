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
