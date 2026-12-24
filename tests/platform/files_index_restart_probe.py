"""Internal benchmark worker; run together with daemon inside one private
mount/PID namespace. Cross-PID-namespace SO_PEERCRED can have pid=0 and is
deliberately not used as a substitute for a same-session client.
"""
import json
import os
from pathlib import Path
import socket
import struct
import subprocess
import sys
import time

root = Path(sys.argv[1])
expected = json.loads((root / "restart-expected.json").read_text())
timeout = float(sys.argv[2])
sock_path = root / "runtime/mosaic-folder-index/socket"


def wait_ready(process):
    deadline = time.monotonic() + min(timeout, 30)
    while time.monotonic() < deadline:
        if process.poll() is not None:
            raise RuntimeError(f"daemon exited {process.returncode}")
        with socket.socket(socket.AF_UNIX) as sock:
            try:
                sock.connect(str(sock_path))
            except OSError:
                time.sleep(0.025)
                continue
            return
    raise TimeoutError("daemon readiness")


def probe(require_stale=False, require_verified_first=False):
    begin_wall = time.time()
    start = time.monotonic()
    deadline = start + timeout
    first = {}
    verified = set()

    with socket.socket(socket.AF_UNIX) as sock:
        sock.connect(str(sock_path))
        request = {"Subscribe": {"id": 1, "generation": 1, "roots": [
            {"path": list(os.fsencode(path)), "priority": "Visible", "policy": "SameMount"}
            for path in expected
        ]}}
        body = json.dumps(request, separators=(",", ":")).encode()
        sock.sendall(struct.pack(">I", len(body)) + body)

        def recv_exact(count):
            data = b""
            while len(data) < count:
                remaining = deadline - time.monotonic()
                if remaining <= 0:
                    raise TimeoutError("verified snapshot")
                sock.settimeout(remaining)
                part = sock.recv(count - len(data))
                if not part:
                    raise EOFError("native daemon disconnected")
                data += part
            return data

        while len(verified) != len(expected):
            size = struct.unpack(">I", recv_exact(4))[0]
            assert 0 < size <= 1048576
            reply = json.loads(recv_exact(size))["Batch"]
            assert reply["id"] == 1 and reply["generation"] == 1
            for rawpath, snapshot in reply["rows"]:
                path = os.fsdecode(bytes(rawpath))
                assert path in expected
                if snapshot["last"] is None:
                    continue
                # A stale cached snapshot must preserve the correct last total.
                assert snapshot["last"] == expected[path], (path, snapshot, expected[path])
                if path not in first:
                    first[path] = {
                        "elapsed_ms": round((time.monotonic() - start) * 1000, 3),
                        "freshness": snapshot["freshness"],
                    }
                    if require_stale:
                        assert snapshot["freshness"] == "Stale", snapshot
                    if require_verified_first:
                        assert snapshot["freshness"] == "Verified", snapshot
                if snapshot["freshness"] == "Verified":
                    assert snapshot["completeness"] == "Complete"
                    verified.add(path)
    return {
        "begin_wall": begin_wall,
        "end_wall": time.time(),
        "first_cached_ms": max(row["elapsed_ms"] for row in first.values()),
        "first_freshness": sorted({row["freshness"] for row in first.values()}),
        "verified_ms": round((time.monotonic() - start) * 1000, 3),
    }


def daemon():
    # The caller binds only this binary and the artificial fixture into bwrap.
    return subprocess.Popen(["/daemon"], stdout=subprocess.DEVNULL)


def stop(process):
    if process.poll() is None:
        process.terminate()
        try:
            process.wait(3)
        except subprocess.TimeoutExpired:
            process.kill()
            process.wait()


p = daemon()
try:
    wait_ready(p)
    # First revalidate inside this namespace (previous GUI benchmark sandbox
    # had a different mount ID). Subsequent probes share this exact namespace.
    prepare = probe()
    warm = probe(require_verified_first=True)
    old_pid = p.pid
    stop(p)
    start_restart = time.monotonic()
    p = daemon()
    assert p.pid != old_pid
    wait_ready(p)
    restart = probe(require_stale=True)
    restart["from_launch_verified_ms"] = round((time.monotonic() - start_restart) * 1000, 3)
    print(json.dumps({"restart_prepare": prepare, "warm_reopen_ipc": warm,
                      "daemon_restart_ipc": restart}), flush=True)
finally:
    stop(p)
