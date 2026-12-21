"""Private endpoints and lifecycle assertions for the Labwc integration fixtures."""
from pathlib import Path
from urllib.parse import unquote


def require_fixture_bus(address, bus_dir):
    prefix = "unix:path="
    if not address.startswith(prefix) or ";" in address:
        raise RuntimeError("integration tests require a private Unix D-Bus endpoint")
    path = Path(unquote(address.removeprefix(prefix).split(",", 1)[0]))
    if not path.is_absolute() or path.parent.resolve() != bus_dir.resolve():
        raise RuntimeError("D-Bus endpoint is outside the integration fixture directory")
    return address


def fixture_environment(parent, root, bus_dir, *, outputs):
    address = require_fixture_bus(parent.get("DBUS_SESSION_BUS_ADDRESS", ""), bus_dir)
    env = {
        key: value for key, value in parent.items()
        if not key.startswith(("PULSE_", "PIPEWIRE_"))
        and key not in {
            "WAYLAND_SOCKET", "DISPLAY", "XAUTHORITY", "XDG_DESKTOP_DIR",
            "DBUS_STARTER_ADDRESS", "DBUS_STARTER_BUS_TYPE",
            "MOSAIC_BLUETOOTH_PAIRING", "MOSAIC_HARDWARE_FIXTURE", "MOSAIC_BRIGHTNESS_FIXTURE_ROOT",
        }
    }
    env.update(
        HOME=str(root / "home"),
        DBUS_SYSTEM_BUS_ADDRESS=address,
        XDG_RUNTIME_DIR=str(root / "runtime"),
        XDG_CONFIG_HOME=str(root / "config"),
        XDG_CONFIG_DIRS=str(root / "empty"),
        XDG_CACHE_HOME=str(root / "cache"),
        XDG_DATA_HOME=str(root / "share"),
        XDG_DATA_DIRS=str(root / "empty"),
        XDG_STATE_HOME=str(root / "state"),
        WAYLAND_DISPLAY="wayland-0",
        WLR_BACKENDS="headless",
        WLR_HEADLESS_OUTPUTS=str(outputs),
        WLR_RENDERER="pixman",
        PULSE_SERVER=f"unix:{root / 'runtime/pulse/native'}",
        GDK_BACKEND="wayland",
        GSK_RENDERER="cairo",
        GTK_A11Y="none",
        GSETTINGS_BACKEND="memory",
        GTK_USE_PORTAL="0",
    )
    return env


def exercise_session(session, ui_ready, services_ready, quit_ui, wait):
    def require(description, check):
        try:
            wait(check)
        except TimeoutError as error:
            raise TimeoutError(f"mosaic-session: {description}") from error

    require("Shell1 did not become ready", ui_ready)
    require("Services1 did not become ready", services_ready)
    quit_ui()
    session.wait(timeout=5)
    if session.returncode != 0:
        raise RuntimeError(f"mosaic-session exited with {session.returncode}")
    require("Shell1 stayed on the bus after shutdown", lambda: not ui_ready())
    require("Services1 stayed on the bus after shutdown", lambda: not services_ready())
