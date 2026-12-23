"""Semantic GTK launcher acceptance on the private vertical fixture; no real apps."""
import json
from pathlib import Path
import subprocess

from native_device_actions import Actions


def exercise(args, env, ctl, wait, launched_marker):
    ui = Actions(env, wait, args.wtype)
    app = "org.mosaic.Shell1"

    def has(names):
        return ui.has(names, app=app)

    def keys(*args_):
        subprocess.run([args.wtype, *args_], env=env, check=True, timeout=5)

    ctl("launcher")
    wait(lambda: has(("All applications", "Все приложения")))
    keys("-k", "Tab", "-M", "shift", "-k", "Tab", "-m", "shift")
    if args.grim:
        check_no_container_frame(args.grim, env)
    # A compositor may restore the header focus after Shift+Tab. Check search in
    # a fresh invocation, where the application deliberately focuses the input.
    keys("-k", "Escape")
    wait(lambda: not has(("All applications", "Все приложения")))
    ctl("launcher")
    wait(lambda: has(("All applications", "Все приложения")))
    keys("not-a-real-fixture-application")
    wait(lambda: has(("No matching applications", "Ничего не найдено")))
    assert not has("Wine App")
    keys("-M", "ctrl", "-k", "a", "-m", "ctrl", "Wine App")
    wait(lambda: has("Wine App") and has(("Search results", "Результаты поиска")))
    keys("-k", "Down")
    # Search has relinquished keyboard focus to the actual launch button.
    target = ui.target("Wine App", "org.a11y.atspi.Action", {"app": app, "focusable": True})
    wait(lambda: ui.call(*target, "org.a11y.atspi.Accessible", "GetState")[0] & (1 << 12))
    keys("-k", "Return")
    wait(launched_marker.is_file)
    result = {"filter_and_empty": True, "keyboard_result_activation": True}
    Path(args.report).with_name("launcher-catalog.json").write_text(json.dumps(result) + "\n")

def check_no_container_frame(grim, env):
    """A keyboard-focus rail cannot span most of the window height. Native controls may
    have local focus rings. Work from pixels on the private HEADLESS-1 surface."""
    ppm = subprocess.check_output([grim, "-o", "HEADLESS-1", "-t", "ppm", "-"], env=env, timeout=5)
    magic, size, maximum, image = ppm.split(b"\n", 3)
    width, height = map(int, size.split())
    assert magic == b"P6" and maximum == b"255" and len(image) == width * height * 3
    # Compare both sides: a simple window-to-desktop brightness boundary is not a rail.
    # Sample the interior band only; panel icons, clock and dock are deliberately excluded.
    top, bottom = height // 4, height * 3 // 4
    for x in range(width // 8 + 4, width * 7 // 8 - 4):
        streak = 0
        for y in range(top, bottom, 3):
            i = (width * y + x) * 3
            # A bright or dark line, with >50/255 contrast in each adjacent direction.
            middle = sum(image[i:i+3])
            left = middle - sum(image[i-12:i-9])
            right = middle - sum(image[i+12:i+15])
            rail = min(left, right) > 150 or max(left, right) < -150
            streak = streak + 3 if rail else 0
            assert streak < (bottom-top)*.90, f"Unexpected tall focus frame at x={x}"
