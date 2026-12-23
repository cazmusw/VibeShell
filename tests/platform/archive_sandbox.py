"""Exercise the normal sandbox launcher on ordinary, tiny private files only."""

import argparse
import os
import subprocess
import tempfile
import zipfile
import struct
import json
from pathlib import Path


def main():
    p = argparse.ArgumentParser()
    p.add_argument("helper")
    helper = p.parse_args().helper
    with tempfile.TemporaryDirectory() as tmp:
        base = Path(tmp)
        source = base / "selected"
        source.write_bytes(b"hello")
        source.chmod(0o600)
        output = base / "result"
        output.touch(mode=0o600)

        def call(*args):
            return subprocess.run(
                [helper, *map(str, args)],
                cwd=base,
                capture_output=True,
                timeout=15,
                env={"HOME": str(base), "PATH": os.defpath},
            )

        # Built-in diagnostics do not print host file names or file contents.
        proc = call("--action", "diagnose", "--input", source, "--output", output)
        assert proc.returncode == 0, proc.stderr
        diag = json.loads(proc.stdout)
        assert (
            diag["isolated_home"] and diag["no_network_device"] and diag["no_host_bus"]
        )
        assert diag["no_new_privs"] and diag["no_controlling_terminal"]
        assert (
            diag["input_regular"]
            and diag["output_empty"]
            and diag["memory_limit_mib"] <= 1024
        )
        assert (
            not call(
                "--action", "diagnose", "--input", source, "--output", source
            ).returncode
            == 0
        )
        assert not call("--action", "diagnose", "--memory-mib", "-1").returncode == 0
        assert source.read_bytes() == b"hello" and output.stat().st_size == 0
        # Pure fixtures: plain text ZIP and a one-page blank PDF. No third-party code or user files.
        zpath = base / "source.zip"
        result = base / "copy"
        result.touch(mode=0o600)
        with zipfile.ZipFile(zpath, "w") as archive:
            archive.writestr("note.txt", b"Mosaic notes " * 300)
        original = zpath.read_bytes()
        v = call("--action", "zip-repair", "--input", zpath, "--output", result)
        assert v.returncode == 0, v.stderr
        with zipfile.ZipFile(result) as checked:
            assert checked.read("note.txt") == b"Mosaic notes " * 300
        assert zpath.read_bytes() == original
        pdf = base / "sheet.pdf"
        data = bytearray(b"%PDF-1.4\n")
        offsets = []
        for i, body in enumerate(
            [
                b"<< /Type /Catalog /Pages 2 0 R >>",
                b"<< /Type /Pages /Count 1 /Kids [3 0 R] >>",
                b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 100 100] >>",
            ],
            1,
        ):
            offsets.append(len(data))
            data.extend(f"{i} 0 obj\n".encode() + body + b"\nendobj\n")
        start = len(data)
        data.extend(b"xref\n0 4\n0000000000 65535 f \n")
        for offset in offsets:
            data.extend(f"{offset:010d} 00000 n \n".encode())
        data.extend(
            f"trailer\n<< /Size 4 /Root 1 0 R >>\nstartxref\n{start}\n%%EOF\n".encode()
        )
        pdf.write_bytes(data)
        png = call("--action", "pdf-preview", "--input", pdf)
        assert png.returncode == 0 and png.stdout.startswith(b"\x89PNG\r\n\x1a\n")
        assert struct.unpack_from(">II", png.stdout, 16) == (800, 800)
        print(
            "Sandbox diagnostics PASS (isolated mounts/network/stdio, resource limits, safe output)."
        )


if __name__ == "__main__":
    main()
