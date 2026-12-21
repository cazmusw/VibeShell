"""Check orchestration separately; the fake nix command does not run Labwc."""
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[1]
RUNNER = ROOT / "scripts/check-platform.sh"


class PlatformRunnerTest(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name)
        self.calls = self.root / "calls"
        self.output = self.root / "nix-output"
        self.output.mkdir()
        (self.output / "session.json").write_text('{"passed":true,"test_stub":true}\n')
        base = self.root / "bin"
        base.mkdir()
        nix = base / "nix"
        nix.write_text(f"#!{shutil.which('sh')}\n"
                       'printf "%s\\n" "$2" >> "$TEST_CALLS"\n'
                       '[ "${TEST_FAIL:-0}" -eq 0 ] || exit 17\n'
                       'printf "%s\\n" "$TEST_OUTPUT"\n')
        nix.chmod(0o700)
        self.env = {**os.environ, "PATH": f"{base}:{os.environ['PATH']}",
                    "TEST_CALLS": str(self.calls), "TEST_OUTPUT": str(self.output)}
        self.destination = self.root / "reports"

    def run_profile(self, profile):
        return subprocess.run(
            ["bash", RUNNER, profile, self.destination], env=self.env,
            capture_output=True, check=False, timeout=5,
        )

    def test_builds_both_requested_attributes_and_keeps_reports_separate(self):
        result = self.run_profile("all")
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(self.calls.read_text().splitlines(),
                         [f"{ROOT}#labwc-smoke", f"{ROOT}#labwc-devices"])
        for profile in ("smoke", "devices"):
            self.assertEqual((self.destination / profile / "session.json").read_text(),
                             (self.output / "session.json").read_text())
        self.assertEqual(self.run_profile("all").returncode, 2)
        self.assertEqual(len(self.calls.read_text().splitlines()), 2)

    def test_failed_build_propagates_exit_and_does_not_publish_a_report(self):
        self.env["TEST_FAIL"] = "1"
        self.assertEqual(self.run_profile("smoke").returncode, 17)
        self.assertFalse((self.destination / "smoke").exists())

    def test_unknown_profile_does_not_invoke_nix(self):
        self.assertEqual(self.run_profile("other").returncode, 2)
        self.assertFalse(self.calls.exists())


if __name__ == "__main__":
    unittest.main()
