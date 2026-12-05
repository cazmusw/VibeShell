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


def prepare(root):
    source = root / 'moving.png'
    source.write_bytes(animation())
    config = root / 'config/mosaic-shell/wallpapers.toml'
    config.write_text(f'[outputs.HEADLESS-1]\nimage="{source}"\nfit="fill"\nfps=12\n'
                      '[outputs.HEADLESS-2]\ncolor=[16,192,48]\n')


def pixel(args, env, output):
    ppm = subprocess.check_output(
        [args.grim, '-o', output, '-s', '1', '-t', 'ppm', '-'], env=env, timeout=5)
    _, geometry, _, pixels = ppm.split(b'\n', 3)
    width, height = map(int, geometry.split())
    index = ((height // 3) * width + (width // 3)) * 3
    return tuple(pixels[index:index + 3])


def run(args, env, ctl, wait):
    red, blue, green = (255, 32, 32), (32, 64, 255), (16, 192, 48)
    wait(lambda: pixel(args, env, 'HEADLESS-1') == red)
    wait(lambda: pixel(args, env, 'HEADLESS-1') == blue)
    assert pixel(args, env, 'HEADLESS-2') == green
    ctl('config', 'set', 'general.reduced_motion=true')
    wait(lambda: pixel(args, env, 'HEADLESS-1') == red)
    end = time.monotonic() + 0.65
    while time.monotonic() < end:
        assert pixel(args, env, 'HEADLESS-1') == red
        time.sleep(0.06)
    assert pixel(args, env, 'HEADLESS-2') == green
    ctl('config', 'set', 'general.reduced_motion=false')
    wait(lambda: pixel(args, env, 'HEADLESS-1') == blue)
