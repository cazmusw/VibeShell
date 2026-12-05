"""Exercise per-output background surfaces and animation on private Wayland outputs."""
import struct
import subprocess
import time
import zlib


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


def prepare(root, ffmpeg):
    config = root / 'config/mosaic-shell/wallpapers.toml'
    if ffmpeg:
        source = root / 'moving.mp4'
        subprocess.run(
            [ffmpeg, '-nostdin', '-v', 'error', '-filter_complex_threads', '1',
             '-f', 'lavfi', '-i', 'color=c=red:s=64x48:r=12:d=0.6',
             '-f', 'lavfi', '-i', 'color=c=blue:s=64x48:r=12:d=0.6',
             '-filter_complex', 'concat=n=2:v=1:a=0', '-threads', '1', '-c:v', 'mpeg4', source],
            check=True, timeout=8)
        key = 'video'
    else:
        source = root / 'moving.png'
        source.write_bytes(animation())
        key = 'image'
    config.write_text(f'[outputs.HEADLESS-1]\n{key}="{source}"\nfit="fill"\nfps=12\n'
                      '[outputs.HEADLESS-2]\ncolor=[16,192,48]\n')


def pixel(args, env, output):
    ppm = subprocess.check_output(
        [args.grim, '-o', output, '-s', '1', '-t', 'ppm', '-'], env=env, timeout=5)
    _, geometry, _, pixels = ppm.split(b'\n', 3)
    width, height = map(int, geometry.split())
    index = ((height // 3) * width + (width // 3)) * 3
    return tuple(pixels[index:index + 3])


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
        from pathlib import Path
        path = Path(f'/proc/{ui.pid}/task/{ui.pid}/children')
        for value in path.read_text().split():
            try:
                if Path(f'/proc/{value}/comm').read_text().strip() == 'ffmpeg':
                    return True
            except FileNotFoundError:
                continue
        return False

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
