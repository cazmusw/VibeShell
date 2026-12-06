"""Exercise per-output background surfaces and animation on private Wayland outputs."""
import struct
import subprocess
import time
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


def run_shared(args, env, ctl, wait, ui, fixture):
    outputs = ('HEADLESS-1', 'HEADLESS-2')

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
    for output in outputs:
        wait(lambda: blue(output))
    ctl('window', 'fullscreen', *window[:2])
    wait(lambda: not decoder_pids(ui))
    ctl('window', 'close', *window[:2])
    wait(lambda: not fixture())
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
    ctl('config', 'set', f'general.borderless_fullscreen_apps=[{borderless[2]}]')
    wait(lambda: not decoder_pids(ui))
    ctl('config', 'set', 'general.borderless_fullscreen_apps=[]')
    ctl('window', 'close', *borderless[:2])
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
