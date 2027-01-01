"""Privileged data is never in the worker's namespace. Run as the calling user."""

import argparse
import os
import resource
import subprocess
import sys
import time
from pathlib import Path

from inputs import Pins


def number(low, high):
    def parse(value):
        n = int(value)
        if not low <= n <= high:
            raise argparse.ArgumentTypeError(f"outside {low}..{high}")
        return n

    return parse


def main():
    parser = argparse.ArgumentParser(allow_abbrev=False)
    parser.add_argument(
        "--action",
        choices=["worker", "diagnose", "pdf-preview", "zip-repair"],
        default="worker",
    )
    parser.add_argument("--input", type=Path, action="append", default=[])
    parser.add_argument("--output", type=Path)
    parser.add_argument("--attest-drop-inputs", action="store_true")
    parser.add_argument("--memory-mib", type=number(64, 32768), default=512)
    parser.add_argument("--cpu-seconds", type=number(1, 86400), default=1800)
    parser.add_argument("--timeout-seconds", type=number(1, 86400), default=1800)
    parser.add_argument("--output-limit", type=number(1, 1 << 48), default=16 << 30)
    parser.add_argument("--threads", type=number(1, 256), default=2)
    parser.add_argument("--nice", type=number(0, 19), default=5)
    parser.add_argument("--io-priority", choices=["normal", "idle"], default="normal")
    args = parser.parse_args()
    if os.getuid() == 0:
        raise ValueError("archive worker must not be run as root")
    if args.action == "pdf-preview" and (len(args.input) != 1 or args.output):
        raise ValueError("preview requires one input and no writable host file")
    if args.action == "zip-repair" and (len(args.input) != 1 or not args.output):
        raise ValueError("repair requires one input and a new private output")
    cfg = {
        k: os.environ["MOSAIC_GUARD_" + k]
        for k in (
            "BWRAP",
            "CLOSURE",
            "PYTHON",
            "WORKER",
            "LIBARCHIVE",
            "7ZZ",
            "PDF",
            "ZIP",
            "IONICE",
            "LZ4",
        )
    }
    deadline = time.monotonic() + args.timeout_seconds
    # Enclosing superviser passes only explicitly pinned bytes/regular files.
    with Pins(deadline, attest=args.attest_drop_inputs) as pins:
        mounts = []
        for i, path in enumerate(args.input):
            pins.mount_input(path, f"/inputs/{i}", mounts)
        if args.output:
            pins.mount_output(args.output, mounts)
        command = [
            "--unshare-all",
            "--unshare-user",
            "--disable-userns",
            "--die-with-parent",
            "--new-session",
            "--cap-drop",
            "ALL",
            "--clearenv",
            "--setenv",
            "HOME",
            "/home/worker",
            "--setenv",
            "LANG",
            "C.UTF-8",
            "--setenv",
            "PATH",
            "/tools",
            "--setenv",
            "TMPDIR",
            "/tmp",
            "--setenv",
            "MOSAIC_LIBARCHIVE",
            cfg["LIBARCHIVE"],
            "--setenv",
            "MOSAIC_7ZZ",
            cfg["7ZZ"],
            "--setenv",
            "MOSAIC_WORKER_THREADS",
            str(args.threads),
            "--setenv",
            "MOSAIC_RAR",
            os.environ.get("MOSAIC_GUARD_RAR", "unavailable"),
            "--setenv",
            "MOSAIC_LZ4",
            cfg["LZ4"],
            "--dir",
            "/tools",
            "--symlink",
            cfg["LZ4"],
            "/tools/lz4",
            "--dir",
            "/home/worker",
            "--dir",
            "/inputs",
            "--dir",
            "/output",
            "--proc",
            "/proc",
            "--dev",
            "/dev",
            "--size",
            "1048576",
            "--tmpfs",
            "/dev/shm",
            "--remount-ro",
            "/dev",
            "--remount-ro",
            "/proc",
            "--size",
            str(min(args.output_limit, 512 << 20, args.memory_mib << 19)),
            "--tmpfs",
            "/tmp",
        ]
        for path in Path(cfg["CLOSURE"]).read_text().splitlines():
            if not path.startswith("/nix/store/") or path.count("/") != 3:
                raise ValueError("invalid runtime closure")
            command.extend(("--ro-bind", path, path))
        command.extend(
            (
                "--ro-bind",
                cfg["WORKER"],
                "/worker",
                "--ro-bind",
                str(Path(__file__).with_name("entry.py")),
                "/run/entry.py",
            )
        )
        if args.attest_drop_inputs:
            # Directories become anonymous tmpfs nodes inside the sandbox. Bind
            # the visible tree to the identities observed on the pinned host fds.
            command.extend(("--setenv", "MOSAIC_DROP_INPUTS", pins.manifest()))
        command.extend(mounts)
        command.extend(("--remount-ro", "/", "--chdir", "/tmp"))
        fd = os.memfd_create("mosaic-archive-launch", os.MFD_CLOEXEC)
        pins.fds.append(fd)
        with os.fdopen(os.dup(fd), "wb") as w:
            w.write(b"\0".join(os.fsencode(x) for x in command) + b"\0")
        os.lseek(fd, 0, os.SEEK_SET)

        def restrict():
            resource.setrlimit(resource.RLIMIT_CORE, (0, 0))
            # Set worker NOFILE after bwrap has consumed its input descriptors.
            for kind, requested in [
                (resource.RLIMIT_AS, args.memory_mib << 20),
                (resource.RLIMIT_CPU, args.cpu_seconds),
                (resource.RLIMIT_FSIZE, args.output_limit),
            ]:
                hard = resource.getrlimit(kind)[1]
                cap = (
                    requested
                    if hard == resource.RLIM_INFINITY
                    else min(requested, hard)
                )
                resource.setrlimit(kind, (cap, cap))
            os.umask(0o077)
            os.nice(args.nice)

        argv = [
            cfg["BWRAP"],
            "--args",
            str(fd),
            "--",
            cfg["PYTHON"],
            "-IB",
            "/run/entry.py",
            args.action,
            cfg["PDF"],
            cfg["ZIP"],
            str(args.output_limit),
        ]
        if args.io_priority == "idle":
            argv = [cfg["IONICE"], "-c", "3", *argv]
        child = subprocess.Popen(
            argv,
            stdin=None,
            stdout=None,
            stderr=None,
            pass_fds=pins.fds,
            preexec_fn=restrict,
        )
        try:
            return child.wait(timeout=max(0.1, deadline - time.monotonic()))
        except subprocess.TimeoutExpired:
            child.kill()
            child.wait()
            print("archive worker exceeded wall-clock limit", file=sys.stderr)
            return 124
        finally:
            if child.poll() is None:
                child.kill()
                child.wait()


if __name__ == "__main__":
    try:
        sys.exit(main())
    except (OSError, ValueError, RuntimeError) as e:
        # Never echo uncontrolled names, backend output, entered passwords or argv.
        print(
            "archive worker could not start safely (" + type(e).__name__ + ")",
            file=sys.stderr,
        )
        sys.exit(1)
