"""Dispatch fixed operations only, after bwrap has completed isolation."""

import json
import os
import resource
import runpy
import shutil
import subprocess
import sys
from pathlib import Path


def main():
    action, pdf, zip_tool, max_output = sys.argv[1:]
    resource.setrlimit(resource.RLIMIT_NOFILE, (128, 128))
    thread_budget = int(os.environ["MOSAIC_WORKER_THREADS"])
    current_limit = resource.getrlimit(resource.RLIMIT_NPROC)[1]
    task_budget = thread_budget + 32
    if current_limit != resource.RLIM_INFINITY:
        task_budget = min(task_budget, current_limit)
    resource.setrlimit(resource.RLIMIT_NPROC, (task_budget, task_budget))
    os.sched_setaffinity(0, sorted(os.sched_getaffinity(0))[:thread_budget])
    if os.getuid() == 0 or os.isatty(0) or os.isatty(1):
        raise RuntimeError("archive worker requires non-interactive user context")
    if action == "diagnose":
        flags = Path("/proc/self/status").read_text().splitlines()
        print(
            json.dumps(
                {
                    "isolated_home": list(Path.home().iterdir()) == [],
                    "no_network_device": all(
                        line.split(":")[0].strip() == "lo"
                        for line in Path("/proc/net/dev").read_text().splitlines()[2:]
                    ),
                    "no_host_bus": "DBUS_SESSION_BUS_ADDRESS" not in os.environ,
                    "no_new_privs": any(
                        x.split() == ["NoNewPrivs:", "1"] for x in flags
                    ),
                    "no_controlling_terminal": not any(
                        os.isatty(fd) for fd in (0, 1, 2)
                    ),
                    "input_regular": Path("/inputs/0").is_file(),
                    "output_empty": Path("/output/archive").stat().st_size == 0,
                    "memory_limit_mib": resource.getrlimit(resource.RLIMIT_AS)[0] >> 20,
                }
            )
        )
    elif action == "pdf-preview":
        os.execv(
            pdf,
            [
                pdf,
                "-f",
                "1",
                "-l",
                "1",
                "-singlefile",
                "-scale-to",
                "800",
                "-png",
                "/inputs/0",
            ],
        )
    elif action == "zip-repair":
        # Info-ZIP builds a replacement on a private bounded tmpfs; no directory on the host is writable.
        Path("/tmp/selected.zip").symlink_to("/inputs/0")
        with open(os.devnull, "rb") as empty:
            subprocess.run(
                [zip_tool, "-F", "/tmp/selected.zip", "--out", "/tmp/recovered.zip"],
                stdin=empty,
                stdout=subprocess.DEVNULL,
                stderr=subprocess.DEVNULL,
                check=True,
            )
        recovered = Path("/tmp/recovered.zip")
        if not recovered.is_file() or recovered.stat().st_size > int(max_output):
            raise ValueError("recovery limit")
        with recovered.open("rb") as src, open("/output/archive", "wb") as dest:
            shutil.copyfileobj(src, dest, length=65536)
    else:
        sys.path.insert(0, "/worker")
        sys.argv = ["/worker/worker.py"]
        runpy.run_path(sys.argv[0], run_name="__main__")


if __name__ == "__main__":
    try:
        main()
    except (OSError, ValueError, RuntimeError, subprocess.CalledProcessError):
        print("isolated archive operation failed", file=sys.stderr)
        sys.exit(1)
