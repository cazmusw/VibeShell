"""Exercise per-output background surfaces and animation on private Wayland outputs."""
import json
import struct
import subprocess
import time
import tomllib
import zlib
from pathlib import Path


def chunk(kind, data):
    return struct.pack('>I', len(data)) + kind + data + struct.pack('>I', zlib.crc32(kind + data))


def animation():
    width, height = 12, 8
    encoded = b'\x89PNG\r\n\x1a\n'
    encoded += chunk(b'IHDR', struct.pack('>IIBBBBB', width, height, 8, 2, 0, 0, 0))
    encoded += chunk(b'acTL', struct.pack('>II', 2, 0))
    for sequence, color in [(0, b'\xff\x20\x20'), (1, b'\x20\x40\xff')]:
        encoded += chunk(b'fcTL', struct.pack('>IIIIIHHBB', sequence, width, height, 0, 0,
                                               1, 5, 0, 0))
        data = zlib.compress((b'\0' + color * width) * height)
        encoded += chunk(b'IDAT' if sequence == 0 else b'fdAT',
                         data if sequence == 0 else struct.pack('>I', sequence + 1) + data)
    return encoded + chunk(b'IEND', b'')


def prepare(root, ffmpeg, shared=False):
    config = root / 'config/mosaic-shell/wallpapers.toml'
    if ffmpeg:
        source = root / 'moving.mp4'
        size = '1280x720' if shared else '64x48'
        duration = '1.5' if shared else '0.6'
        colors = ('red', 'blue', 'lime') if shared else ('red', 'blue')
        inputs = [arg for color in colors for arg in
                  ('-f', 'lavfi', '-i', f'color=c={color}:s={size}:r=12:d={duration}')]
        subprocess.run(
            [ffmpeg, '-nostdin', '-v', 'error', '-filter_complex_threads', '1',
             *inputs, '-filter_complex', f'concat=n={len(colors)}:v=1:a=0',
             '-threads', '1', '-c:v', 'mpeg4', source],
            check=True, timeout=8)
        key = 'video'
    else:
        source = root / 'moving.png'
        source.write_bytes(animation())
        key = 'image'
    media = f'{key}="{source}"\nfit="fill"\nfps=12\n'
    if shared:
        media += 'high_quality=true\ndim=25\n'
    second = media if shared else 'color=[16,192,48]\n'
    config.write_text(f'[outputs.HEADLESS-1]\n{media}[outputs.HEADLESS-2]\n{second}')


def pixel(args, env, output):
    ppm = subprocess.check_output(
        [args.grim, '-o', output, '-s', '1', '-t', 'ppm', '-'], env=env, timeout=5)
    _, geometry, _, pixels = ppm.split(b'\n', 3)
    width, height = map(int, geometry.split())
    index = ((height // 3) * width + (width // 3)) * 3
    return tuple(pixels[index:index + 3])


def decoder_pids(ui):
    path = Path(f'/proc/{ui.pid}/task/{ui.pid}/children')
    pids = set()
    for pid in path.read_text().split():
        try:
            if Path(f'/proc/{pid}/comm').read_text().strip() == 'ffmpeg':
                pids.add(pid)
        except FileNotFoundError:
            pass
    return pids


def live_policy(args, env, wait, ui):
    """External atomic configuration: only this fixture's private XDG tree is touched."""
    root = Path(env['XDG_CONFIG_HOME']).parent
    file = root / 'config/mosaic-shell/wallpapers.toml'
    previous = file.read_bytes()
    def replace(data):
        tmp = file.with_suffix('.next')
        tmp.write_bytes(data)
        tmp.replace(file)
    def solid(path, color):
        path.write_bytes(b'\x89PNG\r\n\x1a\n'
            + chunk(b'IHDR', struct.pack('>IIBBBBB', 12, 8, 8, 2, 0, 0, 0))
            + chunk(b'IDAT', zlib.compress((b'\0' + bytes(color) * 12) * 8))
            + chunk(b'IEND', b''))
    def matches(output, rgb):
        return all(abs(a-b) < 5 for a,b in zip(pixel(args, env, output), rgb))
    try:
        # Start without a current card. The first valid entry must appear immediately.
        one, two = root/'warm.png', root/'cool.png'
        solid(one, (236,60,30)); solid(two, (43,83,238))
        replace(('[outputs.HEADLESS-2.playlist]\nentries=[' + json.dumps(str(one)) + ',' +
                 json.dumps(str(two)) + ']\ninterval_seconds=5\n').encode())
        wait(lambda: matches('HEADLESS-2', (236,60,30)))
        wait(lambda: matches('HEADLESS-2', (43,83,238)))
        if args.wallpaper_video:
            clip=root/'wide.mp4'
            subprocess.run([args.wallpaper_video, '-v', 'error', '-f', 'lavfi', '-i',
                'color=c=red:s=2048x64:r=12:d=1', '-threads', '1', '-c:v', 'mpeg4', clip],
                check=True, timeout=8)
            row='video='+json.dumps(str(clip))+'\nfit="fill"\nnative_quality=true\nfps=12\n'
            text='[outputs.HEADLESS-1]\n'+row+'[outputs.HEADLESS-2]\n'+row
            replace(text.encode())
            wait(lambda: all(matches(out,(253,0,0)) for out in ('HEADLESS-1','HEADLESS-2')))
            shared=wait(lambda: decoder_pids(ui) if len(decoder_pids(ui))==1 else None)
            assert b'scale=2048:64:flags=lanczos' in Path(f'/proc/{next(iter(shared))}/cmdline').read_bytes()
            replace((text+'independent_video=true\n').encode())
            wait(lambda: len(decoder_pids(ui))==2)
    finally:
        replace(previous)
    wait(lambda: matches('HEADLESS-2', (16,192,48)))


def run_shared(args, env, ctl, wait, ui, fixture):
    outputs = ('HEADLESS-1', 'HEADLESS-2')

    def output_for(window):
        rows = (line.split('\t') for line in ctl('window-outputs').stdout.splitlines())
        return next((row[2] for row in rows if row[:2] == window[:2] and len(row) == 3), None)

    def visible_panels():
        return {output['connector'] for output in tomllib.loads(ctl('outputs').stdout)['outputs']
                if output['panel_mapped']}

    def dock_visible():
        return tomllib.loads(ctl('dock', 'state').stdout)['visible']

    def blue(output):
        red, green, value = pixel(args, env, output)
        return red < 5 and green < 5 and 185 <= value <= 196

    for output in outputs:
        wait(lambda: blue(output))
    running = decoder_pids(ui)
    assert len(running) == 1, running
    arguments = Path(f'/proc/{next(iter(running))}/cmdline').read_bytes()
    assert b'scale=1280:720:flags=lanczos' in arguments, arguments
    ctl('config', 'set', 'general.reduced_motion=true')
    wait(lambda: not decoder_pids(ui))
    for output in outputs:
        wait(lambda: 185 <= pixel(args, env, output)[0] <= 196)
    ctl('config', 'set', 'general.reduced_motion=false')
    for output in outputs:
        wait(lambda: blue(output))
    restarted = decoder_pids(ui)
    assert len(restarted) == 1 and restarted.isdisjoint(running), restarted

    ctl('launch', 'mosaic-stage-0-probe.desktop')
    window = wait(fixture)
    covered = wait(lambda: output_for(window))
    ctl('config', 'set', f'dock.preferred_output="{covered}"')
    for output in outputs:
        wait(lambda: blue(output))
    ctl('window', 'fullscreen', *window[:2])
    wait(lambda: not decoder_pids(ui))
    wait(lambda: visible_panels() == set(outputs) - {covered} and not dock_visible())
    assert ctl('dock', 'show', covered, ok=False).returncode != 0
    assert not dock_visible()
    ctl('window', 'close', *window[:2])
    wait(lambda: not fixture())
    wait(lambda: visible_panels() == set(outputs) and dock_visible())
    resumed = wait(lambda: decoder_pids(ui) or None)
    assert len(resumed) == 1 and resumed.isdisjoint(restarted), resumed
    arguments = Path(f'/proc/{next(iter(resumed))}/cmdline').read_bytes().split(b'\0')
    assert b'-ss' in arguments, arguments
    position = arguments[arguments.index(b'-ss') + 1]
    assert position.endswith(b'us') and int(position[:-2]) >= 1_500_000, position

    def green_before_red():
        colors = [pixel(args, env, output) for output in outputs]
        assert all(red < 185 for red, _, _ in colors), colors
        return all(green >= 185 for _, green, _ in colors)

    wait(green_before_red)
    # After the resumed segment, the next cycle includes the red opening.
    for output in outputs:
        wait(lambda: 185 <= pixel(args, env, output)[0] <= 196)
    for output in outputs:
        wait(lambda: blue(output))

    ctl('launch', 'mosaic-stage-0-probe.desktop')
    borderless = wait(fixture)
    covered = wait(lambda: output_for(borderless))
    ctl('config', 'set', f'dock.preferred_output="{covered}"')
    rule = json.dumps(json.loads(borderless[2]) + '.desktop')
    ctl('config', 'set', f'general.borderless_fullscreen_apps=[{rule}]')
    wait(lambda: not decoder_pids(ui))
    wait(lambda: visible_panels() == set(outputs) - {covered} and not dock_visible())
    assert ctl('dock', 'show', covered, ok=False).returncode != 0
    assert not dock_visible()
    ctl('config', 'set', 'general.borderless_fullscreen_apps=[]')
    ctl('window', 'close', *borderless[:2])
    wait(lambda: visible_panels() == set(outputs) and dock_visible())
    for output in outputs:
        wait(lambda: blue(output))


def run(args, env, ctl, wait, ui):
    red, blue, green = (255, 32, 32), (32, 64, 255), (16, 192, 48)
    if args.wallpaper_video:
        red, blue = (253, 0, 0), (0, 0, 254)

    def approx(target):
        return all(abs(a - b) <= 3 for a, b in zip(pixel(args, env, 'HEADLESS-1'), target))

    wait(lambda: approx(red))
    wait(lambda: approx(blue))
    if args.wallpaper_video:
        wait(lambda: approx(red))
        wait(lambda: approx(blue))

    def decoder_running():
        return bool(decoder_pids(ui))

    if args.wallpaper_video:
        assert decoder_running()
    assert pixel(args, env, 'HEADLESS-2') == green
    ctl('config', 'set', 'general.reduced_motion=true')
    wait(lambda: approx(red))
    if args.wallpaper_video:
        wait(lambda: not decoder_running())
    end = time.monotonic() + 0.65
    while time.monotonic() < end:
        assert approx(red)
        time.sleep(0.06)
    assert pixel(args, env, 'HEADLESS-2') == green
    ctl('config', 'set', 'general.reduced_motion=false')
    wait(lambda: approx(blue))

    live_policy(args, env, wait, ui)
