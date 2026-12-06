"""Exercise the desktop grid on a private XDG desktop and Wayland seat."""
from pathlib import Path
import json
import os
import select
import subprocess
import sys
import time
import tomllib
import zipfile


def prepare(root, env, apps):
    home = root / 'desktop-home'
    home.mkdir()
    env['HOME'] = str(home)
    templates = home / 'Templates'
    templates.mkdir()
    (templates / 'Fixture.txt').write_bytes(b'User template\n')
    (root / 'config/user-dirs.dirs').write_text(
        'XDG_DESKTOP_DIR="$HOME/Workspace"\nXDG_TEMPLATES_DIR="$HOME/Templates"\n')
    commands = root / 'commands'
    commands.mkdir()
    terminal = commands / 'xdg-terminal-exec'
    terminal.write_text(
        f'#!{sys.executable}\nfrom pathlib import Path\n'
        f'Path({str(root / "terminal-directory")!r}).write_text(str(Path.cwd()))\n')
    terminal.chmod(0o700)
    runner = commands / 'mosaic-umu-run'
    runner.write_text(
        f'#!{sys.executable}\nimport json, sys\nfrom pathlib import Path\n'
        f'Path({str(root / "desktop-windows-launch.json")!r}).write_text(json.dumps(sys.argv[1:]))\n'
    )
    runner.chmod(0o700)
    env['PATH'] = str(commands) + os.pathsep + env['PATH']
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

    def click(x, y, button=272):
        send(f'move {x} {y}')
        send(f'button {button} 1')
        send(f'button {button} 0')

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
    def menu_at(x, y, tabs):
        region = f'{max(0, x - 115)},{y + 60} 335x115'
        before = capture(region)
        click(x, y, 273)
        wait(lambda: capture(region) != before)
        type_keys(*(('-k', 'Tab') * tabs), '-k', 'Return')

    # The desktop accepts background actions even before its directory exists.
    menu_at(350, 200, 0)
    wait(lambda: capture(center) != center_empty)
    type_keys('Created from desktop', '-k', 'Return')
    created = desktop / 'Created from desktop'
    wait(created.is_dir)
    wait(lambda: capture(center) == center_empty)
    created.rmdir()
    wait(lambda: image() == empty)

    def choose_template(*keys):
        menu_at(350, 200, 1)
        wait(lambda: capture(center) != center_empty)
        type_keys('-k', 'Tab', '-k', 'space', *keys, '-k', 'Return')
        type_keys('-M', 'shift', '-k', 'Tab', '-m', 'shift', '-k', 'Return')
        wait(lambda: capture(center) == center_empty)

    choose_template('-k', 'End')
    user_file = desktop / 'Fixture.txt'
    wait(user_file.is_file)
    assert user_file.read_bytes() == b'User template\n'
    user_file.unlink()
    wait(lambda: image() == empty)

    choose_template('-k', 'Home', '-k', 'Down', '-k', 'Down')
    archive = desktop / 'Архив ZIP.zip'
    wait(archive.is_file)
    assert zipfile.is_zipfile(archive)
    archive.unlink()
    wait(lambda: image() == empty)

    menu_at(350, 200, 1)
    wait(lambda: capture(center) != center_empty)
    type_keys('Empty.txt', '-k', 'Return')
    blank = desktop / 'Empty.txt'
    wait(blank.is_file)
    wait(lambda: capture(center) == center_empty)
    wait(lambda: image() != empty)
    menu_at(60, panel_height + 40, 1)
    wait(lambda: capture(center) != center_empty)
    type_keys('Renamed', '-k', 'Return')
    renamed = desktop / 'Renamed.txt'
    wait(renamed.is_file)
    wait(lambda: capture(center) == center_empty)
    assert not blank.exists()
    click(60, panel_height + 40)
    type_keys('-k', 'F2')
    wait(lambda: capture(center) != center_empty)
    type_keys('-k', 'Escape')
    wait(lambda: capture(center) == center_empty)
    assert renamed.is_file()

    menu_at(60, panel_height + 40, 2)
    wait(lambda: capture(center) != center_empty)
    type_keys('-k', 'Escape')
    wait(lambda: capture(center) == center_empty)
    renamed.unlink()
    wait(lambda: image() == empty)

    menu_at(350, 200, 3)
    terminal = root / 'terminal-directory'
    wait(lambda: terminal.is_file() and terminal.read_text() == str(desktop))

    source = root / 'For paste.txt'
    source.write_text('Paste from another application\n')
    owner = subprocess.Popen(
        [args.wl_copy, '--foreground', '--type', 'text/uri-list'],
        env=env, stdin=subprocess.PIPE)
    children.append(owner)
    owner.stdin.write((source.as_uri() + '\r\n').encode())
    owner.stdin.close()
    paste = str(Path(args.wl_copy).with_name('wl-paste'))
    wait(lambda: b'text/uri-list' in subprocess.run(
        [paste, '--list-types'], env=env, capture_output=True, timeout=5,
        check=False).stdout.splitlines())
    menu_at(350, 200, 2)
    pasted = desktop / source.name
    wait(pasted.is_file)
    assert pasted.read_bytes() == source.read_bytes()
    owner.terminate()
    owner.wait(timeout=5)
    pasted.unlink()
    wait(lambda: image() == empty)

    executable = desktop / "Тест 'Desktop'.EXE"
    executable.write_bytes(b'Windows launcher fixture')
    wait(lambda: image() != empty)
    click(60, panel_height + 40)
    click(60, panel_height + 40)
    launched = root / 'desktop-windows-launch.json'
    wait(launched.is_file)
    assert json.loads(launched.read_text()) == ['--', str(executable)]
    executable.unlink()
    send('move 320 180')
    wait(lambda: image() == empty)

    note = desktop / 'A note.txt'
    note.write_text('Desktop file fixture\n')
    wait(lambda: image() != empty)
    # Filename glyphs must be painted below the bottom of the file icon.
    def filename_pixels():
        ppm = subprocess.check_output(
            [args.grim, '-t', 'ppm', '-s', '1', '-g',
             f'18,{panel_height + 74} 90x18', '-'], env=env, timeout=5)
        pixels = ppm.split(b'\n', 3)[-1]
        stride = 90 * 3
        return sum(
            any(min(pixels[i:i+3]) >= 160 for i in range(y, y + stride, 3))
            for y in range(0, len(pixels), stride))

    wait(lambda: filename_pixels() >= 7)
    (Path(args.report).parent / 'desktop-populated.png').write_bytes(image())
    menu_at(60, panel_height + 40, 0)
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
    def copied_location():
        type_keys('-M', 'ctrl', '-k', 'l', '-m', 'ctrl', '-s', '120',
                  '-M', 'ctrl', '-k', 'a', '-k', 'c', '-m', 'ctrl')
        result = subprocess.run(
            [paste, '--no-newline'], env=env, capture_output=True, timeout=5, check=False)
        return result.stdout == os.fsencode(folder)

    wait(copied_location)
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

    via_menu = desktop / 'E remove via menu.txt'
    via_menu.touch()
    wait(lambda: image() != empty)
    menu_at(60, panel_height + 40, 3)
    wait(lambda: capture(center) != center_empty)
    type_keys('-k', 'Tab', '-k', 'Return')
    wait(lambda: not via_menu.exists())
    assert (files / via_menu.name).is_file()

    first = desktop / 'A selected.txt'
    second = desktop / 'B selected.txt'
    first.write_text('First selected file\n')
    second.write_text('Second selected file\n')
    wait(lambda: image() != empty and image(120) != folder_before)
    send(f'move 275 {panel_height + 145}')
    send('button 272 1')
    send(f'move 230 {panel_height + 90}')
    send(f'move 25 {panel_height + 19}')
    time.sleep(.15)
    (Path(args.report).parent / 'desktop-marquee-active.png').write_bytes(capture('10,35 350x140'))
    send('button 272 0')
    type_keys('-M', 'ctrl', '-k', 'c', '-m', 'ctrl')
    offer = subprocess.run(
        [paste, '--type', 'text/uri-list'], env=env, capture_output=True, timeout=5, check=False)
    assert set(offer.stdout.decode().strip().splitlines()) == {first.as_uri(), second.as_uri()}, (offer.stdout, offer.stderr)

    # Cut from the desktop to Files, then back while Files still owns the clipboard.
    transfer_folder = root / 'transfer-destination'
    transfer_folder.mkdir()
    type_keys('-M', 'ctrl', '-k', 'x', '-m', 'ctrl')

    def check_cut(expected):
        value = subprocess.run(
            [paste, '--type', 'x-special/gnome-copied-files'], env=env,
            capture_output=True, timeout=5, check=False)
        lines = value.stdout.decode().strip().splitlines()
        return lines[:1] == ['cut'] and set(lines[1:]) == {path.as_uri() for path in expected}

    wait(lambda: check_cut([first, second]))
    app = subprocess.Popen(
        [str(Path(args.shell).resolve().with_name('mosaic-files')), str(transfer_folder)], env=env)
    children.append(app)
    target_window = wait(lambda: next(
        (window for window in windows() if window[2] == '"org.mosaic.Files"' and window[3] == 'true'), None))
    type_keys('-M', 'ctrl', '-k', 'v', '-m', 'ctrl')
    moved = [transfer_folder / path.name for path in (first, second)]
    wait(lambda: all(path.is_file() for path in moved) and not first.exists() and not second.exists())
    # Files refreshes the destination after its transfer worker completes.
    type_keys('-s', '200', '-M', 'ctrl', '-k', 'a', '-k', 'x', '-m', 'ctrl')
    wait(lambda: check_cut(moved))
    ctl('window', 'minimize', *target_window[:2])
    wait(lambda: any(window[:2] == target_window[:2] and window[4] == 'true' for window in windows()))
    click(380, 185)
    type_keys('-M', 'ctrl', '-k', 'v', '-m', 'ctrl')
    wait(lambda: first.is_file() and second.is_file() and not any(path.exists() for path in moved))
    assert {first.read_text(), second.read_text()} == {'First selected file\n', 'Second selected file\n'}

    def drag_through(*points):
        x, y = points[0]
        send(f'move {x} {y}')
        send('button 272 1')
        time.sleep(.10)
        for x, y in points[1:]:
            send(f'move {x} {y}')
            time.sleep(.09)
        send('button 272 0')

    wait(lambda: image() != empty)
    ctl('window', 'activate', *target_window[:2])
    wait(lambda: any(window[:2] == target_window[:2] and window[3] == 'true' for window in windows()))
    drag_through((60, panel_height + 40), (108, panel_height + 45), (355, 282), (470, 370))
    wait(moved[0].is_file)
    assert moved[0].read_bytes() == first.read_bytes()
    first.unlink()
    time.sleep(.35)
    drag_through((420, 265), (348, 266), (126, 276), (55, 294))
    wait(first.is_file)
    assert first.read_bytes() == moved[0].read_bytes()
    ctl('window', 'close', *target_window[:2])

    wait(lambda: not any(window[:2] == target_window[:2] for window in windows()))
    wait(lambda: capture(center) == center_empty)
    destination_before = image(224)
    desktop_folder = desktop / 'Z Drop here'
    desktop_folder.mkdir()
    wait(lambda: image(224) != destination_before)
    click(380, 185)
    folder_at_rest = image(224)
    drag_through((60, panel_height + 40), (105, panel_height + 47),
                 (185, panel_height + 46), (265, panel_height + 42))
    dropped = desktop_folder / first.name
    wait(dropped.is_file)
    wait(lambda: not first.exists())
    assert dropped.read_text() == 'First selected file\n'
    send('move 380 185')
    wait(lambda: image(224) == folder_at_rest)
    first.write_bytes(dropped.read_bytes())
    wait(lambda: image() != empty)
    first_icon = capture(f'43,{panel_height + 28} 40x40')

    empty_slot = f'434,{panel_height + 204} 86x75'
    blank = capture(empty_slot)
    drag_through((60, panel_height + 40), (107, panel_height + 48),
                 (292, panel_height + 135), (469, panel_height + 232))
    send('move 380 185')
    wait(lambda: image() == empty and capture(empty_slot) != blank)
    assert first.read_text() == 'First selected file\n'
    assert dropped.read_bytes() == first.read_bytes()
    state_file = Path(env['XDG_STATE_HOME']) / 'mosaic/desktop-layout.toml'

    def saved():
        return state_file.is_file() and tomllib.loads(state_file.read_text())['cells'].get(
            first.as_uri()) == {'column': 4, 'row': 2}

    wait(saved)

    # The sparse area belongs to the desktop background even inside the grid.
    # Selection paint and hover must never change a different tile's geometry.
    click(469, panel_height + 232)
    send('move 380 185')
    selected_icon = capture(empty_slot)
    assert image(224) == folder_at_rest
    click(165, panel_height + 225)
    send('move 380 185')
    wait(lambda: capture(empty_slot) != selected_icon)
    assert capture(f'459,{panel_height + 212} 40x40') == first_icon
    assert image(224) == folder_at_rest

    group_slot = f'542,{panel_height + 297} 190x76'
    group_blank = capture(group_slot)
    drag_through((350, panel_height + 145), (311, panel_height + 128),
                 (120, panel_height + 17))
    drag_through((164, panel_height + 40), (201, panel_height + 45),
                 (392, panel_height + 190), (574, panel_height + 321))
    send('move 380 185')

    def group_saved():
        positions = tomllib.loads(state_file.read_text())['cells']
        return (positions[second.as_uri()] == {'column': 5, 'row': 3}
                and positions[desktop_folder.as_uri()] == {'column': 6, 'row': 3})

    wait(lambda: group_saved() and capture(group_slot) != group_blank)
    assert second.is_file() and desktop_folder.is_dir()
    (Path(args.report).parent / 'desktop-manual-placement.png').write_bytes(
        capture(f'10,{panel_height + 6} 736x384'))

    def check_restored():
        wait(lambda: image() == empty and capture(empty_slot) != blank
             and capture(group_slot) != group_blank)
        assert saved() and group_saved() and first.is_file()

    if args.randr and args.scale == 1 and not args.monitors:
        def resize(scale):
            subprocess.run(
                [args.randr, '--output', output['connector'], '--scale', str(scale)],
                env=env, check=True, timeout=5)

        def width():
            return next(output_state['width'] for output_state in
                        tomllib.loads(ctl('outputs').stdout)['outputs']
                        if output_state['connector'] == output['connector'])

        def visible_file_falls_back_to_first_cell():
            ppm = subprocess.check_output(
                [args.grim, '-t', 'ppm', '-s', '1', '-g',
                 f'25,{panel_height + 23} 70x70', '-'], env=env, timeout=5)
            pixels = ppm.split(b'\n', 3)[-1]
            return any(min(pixels[i:i+3]) >= 160 for i in range(0, len(pixels), 3))

        resize(3)
        try:
            wait(lambda: width() < output['width'] // 2 and visible_file_falls_back_to_first_cell())
            assert saved() and group_saved()
        finally:
            resize(1)
        wait(lambda: width() == output['width'])
        check_restored()

    return check_restored
