"""Structural guard: opening Settings must never create a second wallpaper layer."""
from pathlib import Path
src = Path(__file__).resolve().parents[2] / "src"
api = (src / "wallpaper.rs").read_text()
assert "settings_page" in api and "preview_in_settings" in api, "Settings has no standalone wallpaper API"
editor = (src / "wallpaper/ui/settings_editor.rs").read_text()
for entry in ["Wallpapers::new", "init_layer_shell", "watch_session(", "sync_power_watch(", "Layer::Background"]:
    assert entry not in editor, f"desktop ownership leaked into Settings: {entry}"
view = (src / "wallpaper/ui/preferences.rs").read_text()
assert "impl Editor" in view and "impl Wallpapers" not in view
assert "mosaic-settings" not in view, "an embedded page cannot reopen the Settings executable"
print("Standalone wallpaper editor ownership: PASS")
