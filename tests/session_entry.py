"""Run the installed session layout with controlled UI and service processes."""
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[1]


class SessionEntryTest(unittest.TestCase):
    def test_ui_exit_status_is_returned_and_owned_service_is_reaped(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            bindir = root / "bin"
            bindir.mkdir()
            shutil.copy2(ROOT / "scripts/mosaic-session", bindir / "mosaic-session")
            # The UI waits for the daemon to start: test the supervisor, not scheduling.
            programs = {
                "mosaic-services": 'echo "$$" > "$STATE/pid"; exec sleep 15',
                "mosaic-shell": 'while [ ! -s "$STATE/pid" ]; do sleep 0.02; done; exit 23',
                "shellctl": 'printf "%s %s %s\\n" "$1" "$2" "$3" >> "$STATE/events"',
            }
            sh = shutil.which("sh")
            self.assertIsNotNone(sh)
            for name, program in programs.items():
                path = bindir / name
                path.write_text(f"#!{sh}\n{program}\n")
                path.chmod(0o755)
            session = subprocess.run(
                ["sh", str(bindir / "mosaic-session")],
                env={**os.environ, "STATE": tmp}, timeout=8, check=False,
            )
            self.assertEqual(session.returncode, 23)
            self.assertEqual((root / "events").read_text().splitlines(), [
                "__session-event start 0", "__session-event ui_exit 23",
            ])
            with self.assertRaises(ProcessLookupError):
                os.kill(int((root / "pid").read_text()), 0)


if __name__ == "__main__":
    unittest.main()
