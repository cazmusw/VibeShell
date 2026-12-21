import os
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest

from session_isolation import fixture_environment, require_fixture_bus, exercise_session


class SessionIsolationTest(unittest.TestCase):
    def test_inherited_session_endpoints_are_replaced(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            bus_dir = root / "bus"
            address = f"unix:path={bus_dir}/dbus-123,guid=0000"
            parent = {
                "DBUS_SESSION_BUS_ADDRESS": address,
                "DBUS_SYSTEM_BUS_ADDRESS": "unix:path=/run/dbus/system_bus_socket",
                "PULSE_SERVER": "unix:/run/user/1000/pulse/native",
                "PULSE_COOKIE": "/home/test/.cookie",
                "WAYLAND_SOCKET": "5",
                "DISPLAY": ":0",
                "HOME": "/home/test",
                "GTK_USE_PORTAL": "1",
                "XDG_CONFIG_DIRS": "/home/test/public-config",
                "XDG_DESKTOP_DIR": "/home/test/Desktop",
                "MOSAIC_BLUETOOTH_PAIRING": "1",
            }
            env = fixture_environment(parent, root, bus_dir, outputs=2)
            self.assertEqual(env["DBUS_SYSTEM_BUS_ADDRESS"], address)
            self.assertEqual(env["WLR_HEADLESS_OUTPUTS"], "2")
            self.assertEqual(env["HOME"], str(root / "home"))
            self.assertEqual(env["XDG_RUNTIME_DIR"], str(root / "runtime"))
            self.assertEqual(env["XDG_CONFIG_DIRS"], str(root / "empty"))
            self.assertEqual(env["GTK_USE_PORTAL"], "0")
            self.assertEqual(env["PULSE_SERVER"], f"unix:{root / 'runtime/pulse/native'}")
            for key in ("PULSE_COOKIE", "WAYLAND_SOCKET",
                        "DISPLAY", "XDG_DESKTOP_DIR", "MOSAIC_BLUETOOTH_PAIRING"):
                self.assertNotIn(key, env)
            self.assertIn("PULSE_SERVER", parent)

    def test_real_or_missing_session_address_is_rejected(self):
        bus_dir = Path("/tmp/fixture")
        for address in ("", "unix:path=/run/user/1000/bus",
                        "tcp:host=127.0.0.1,port=123",
                        "unix:path=/tmp/fixture-sibling/bus",
                        "unix:path=/tmp/fixture/../bus"):
            with self.subTest(address=address), self.assertRaises(RuntimeError):
                require_fixture_bus(address, bus_dir)

    def test_vertical_entry_point_refuses_an_inherited_bus_before_starting(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            missing = root / "not-a-program"
            arguments = [sys.executable, "-B", str(Path(__file__).with_name("vertical.py")),
                         "--fixture-bus-dir", str(root / "private-bus")]
            for flag in ("labwc", "shell", "services", "ctl", "probe"):
                arguments += ["--" + flag, str(missing)]
            arguments += ["--report", str(root / "report.json")]
            result = subprocess.run(
                arguments,
                env={**os.environ, "DBUS_SESSION_BUS_ADDRESS": "unix:path=/run/user/1000/bus"},
                capture_output=True, timeout=5, check=False,
            )
            self.assertNotEqual(result.returncode, 0)
            self.assertIn(b"outside the integration fixture directory", result.stderr)
            self.assertFalse((root / "report.json").exists())

    def test_waits_for_both_daemons_before_quitting_and_checks_both_stop(self):
        calls = []

        class Session:
            returncode = 0

            def wait(self, *, timeout):
                calls.append(("session-exit", timeout))

        def ready(component):
            def check():
                calls.append(component)
                return calls.count(component) == 1
            return check

        def wait(check):
            self.assertTrue(check())

        def quit_ui():
            calls.append("quit")

        exercise_session(Session(), ready("ui"), ready("services"), quit_ui, wait)
        self.assertEqual(calls, ["ui", "services", "quit", ("session-exit", 5), "ui", "services"])


if __name__ == "__main__":
    unittest.main()
