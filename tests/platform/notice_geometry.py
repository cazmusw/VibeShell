"""Find notification backgrounds in a fixture frame instead of hard-coding button positions."""
import subprocess

DARK_CARD = (27, 37, 50)
LIGHT_CARD = (240, 243, 248)
LIGHT_FOCUS = (0, 81, 169)


def ppm(args, env, geometry):
    data = subprocess.check_output(
        [args.grim, "-t", "ppm", "-g", geometry, "-"], env=env, timeout=5,
    )
    magic, size, maximum, pixels = data.split(b"\n", 3)
    assert magic == b"P6" and maximum == b"255"
    width, height = map(int, size.split())
    assert len(pixels) == width * height * 3
    return width, height, pixels


def cards(args, env, geometry, color):
    x, y = map(int, geometry.split()[0].split(","))
    width, height, pixels = ppm(args, env, geometry)
    rgb = bytes(color)
    result = []
    top = None
    left, right = width, 0
    for row in range(height + 1):
        start = row * width * 3
        line = pixels[start:start + width * 3]
        if line.count(rgb) >= 48:
            # Take only pixel-aligned matches.
            indices = [i // 3 for i in range(0, len(line), 3) if line[i:i + 3] == rgb]
            if indices:
                top = row if top is None else top
                left, right = min(left, indices[0]), max(right, indices[-1] + 1)
                continue
        if top is not None and row - top >= 48:
            result.append((x + left, y + top, right - left, row - top))
        top = None
        left, right = width, 0
    return result


def focus_on_content(args, env, card, color):
    x, y, width, height = card
    # The independent close button is in the rightmost 40 pixels.
    _, _, pixels = ppm(args, env, f"{x + 5},{y + 3} {width - 50}x{height - 6}")
    rgb = bytes(color)
    return sum(pixels[i:i + 3] == rgb for i in range(0, len(pixels), 3)) >= 25
