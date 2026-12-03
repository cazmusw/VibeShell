"""Exercise the desktop grid on a private XDG desktop and Wayland seat."""
from pathlib import Path
import select
import subprocess
import sys
import time
import tomllib


def prepare(root, env, apps):
    home = root / 'desktop-home'
    home.mkdir()
    (home / 'Workspace').mkdir()
    env['HOME'] = str(home)
    (root / 'config/user-dirs.dirs').write_text('XDG_DESKTOP_DIR="$HOME/Workspace"\n')
    handler = root / 'desktop-open.py'
    handler.write_text(
        'from pathlib import Path\nimport sys\n'
        f'Path({str(root / "desktop-opened")!r}).write_text(sys.argv[1])\n')
    (apps / 'desktop-text-handler.desktop').write_text(
        '[Desktop Entry]\nType=Application\nName=Desktop text fixture\n'
        f'Exec="{sys.executable}" "{handler}" %f\nMimeType=text/plain;\n')
    (root / 'config/mimeapps.list').write_text(
        '[Default Applications]\ntext/plain=desktop-text-handler.desktop;\n')


def run(args, root, env, children, ctl, wait, windows):
    desktop = Path(env['HOME']) / 'Workspace'
    output = wait(lambda: next(
        (output for output in tomllib.loads(ctl('outputs').stdout)['outputs']
         if output['panel_height'] > 0),
        None))
    panel_height = output['panel_height']
    pointer = subprocess.Popen(
        [args.pointer, str(output['width']), str(output['height'])],
        env=env, stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True)
    children.append(pointer)

    def send(command):
        pointer.stdin.write(command + '\n')
        pointer.stdin.flush()
        assert select.select([pointer.stdout], [], [], 3)[0]
        assert pointer.stdout.readline().strip() == 'ok'

    def click(x, y):
        send(f'move {x} {y}')
        send('button 272 1')
        send('button 272 0')

    def type_keys(*keys):
        subprocess.run([args.wtype, "-s", "100", *keys], env=env, check=True, timeout=5)

    def capture(region):
        return subprocess.check_output([args.grim, '-g', region, '-'], env=env, timeout=5)

    def image(x=16):
        return capture(f'{x},{panel_height + 16} 88x72')

    center = f'{output["width"] // 2 - 100},{output["height"] // 2 - 60} 200x120'

    def confirm_trash(accept):
        before = capture(center)
        type_keys('-k', 'Delete')
        wait(lambda: capture(center) != before)
        if accept:
            type_keys('-k', 'Tab', '-k', 'Return')
        else:
            type_keys('-k', 'Return')
        wait(lambda: capture(center) == before)

    # Allow the initial output and panel layout to settle before the comparison.
    time.sleep(.15)
    empty = image()
    center_empty = capture(center)
    (Path(args.report).parent / 'desktop-empty.png').write_bytes(empty)
    note = desktop / 'A note.txt'
    note.write_text('Desktop file fixture\n')
    wait(lambda: image() != empty)
    (Path(args.report).parent / 'desktop-populated.png').write_bytes(image())
    click(60, panel_height + 40)
    click(60, panel_height + 40)
    send('move 320 180')
    opened = root / 'desktop-opened'
    wait(lambda: opened.is_file() and opened.read_text() == str(note))

    folder_before = image(120)
    folder = desktop / 'B folder'
    folder.mkdir()
    marker = folder / 'marker.txt'
    marker.write_text('Keep folder contents in Trash\n')
    wait(lambda: image(120) != folder_before)
    click(164, panel_height + 40)
    click(164, panel_height + 40)
    files_window = wait(lambda: next(
        (window for window in windows() if window[2] == '"org.mosaic.Files"'), None))
    wait(lambda: any(window[:2] == files_window[:2] and window[3] == 'true' for window in windows()))
    click(420, 265)
    click(420, 265)
    wait(lambda: opened.read_text() == str(marker))
    ctl('window', 'close', *files_window[:2])
    wait(lambda: not any(window[2] == '"org.mosaic.Files"' for window in windows()))
    wait(lambda: capture(center) == center_empty)

    click(60, panel_height + 40)
    before = capture(center)
    type_keys('-s', '100', '-k', 'Escape', '-s', '150', '-k', 'Delete', '-s', '200')
    assert capture(center) == before and note.is_file() and marker.is_file()

    click(60, panel_height + 40)
    confirm_trash(accept=False)
    assert note.is_file() and marker.is_file()
    click(60, panel_height + 40)

    type_keys('-M', 'ctrl', 'a', '-m', 'ctrl')
    confirm_trash(accept=True)
    wait(lambda: not note.exists() and not folder.exists())

    files = root / 'share/Trash/files'
    assert any(p.read_text() == 'Desktop file fixture\n' for p in files.iterdir() if p.is_file())
    assert any((p / marker.name).is_file() for p in files.iterdir() if p.is_dir())
    send('move 320 180')
    wait(lambda: image() == empty)

    recreated = desktop / 'C external change.txt'
    recreated.write_text('Watch for changes made outside Mosaic\n')
    wait(lambda: image() != empty)
    click(60, panel_height + 40)
    confirm_trash(accept=True)
    wait(lambda: not recreated.exists())
    send('move 320 180')
    wait(lambda: image() == empty)

    external = desktop / 'D removed externally.txt'
    for number in range(25):
        pending = desktop / f'atomic-{number}.txt'
        pending.write_text('Rapid atomic save\n')
        pending.replace(external)
    wait(lambda: image() != empty)
    external.unlink()
    wait(lambda: image() == empty)
