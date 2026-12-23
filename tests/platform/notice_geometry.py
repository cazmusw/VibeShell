"""Find notification backgrounds in a fixture frame instead of hard-coding button positions."""
import subprocess

DARK_CARD = (32, 33, 38)
LIGHT_CARD = (250, 250, 251)
LIGHT_FOCUS = (47, 61, 94)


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
    top = last = None
    left, right = width, 0
    for row in range(height + 1):
        start = row * width * 3
        line = pixels[start:start + width * 3]
        # A now-filled action can occupy nearly all of a wide card. Keep its
        # row if both previously observed side gutters still have card pixels;
        # never include blank desktop or the gap between two distinct cards.
        side_gutters = (top is not None and right - left >= 48 and row < height
                        and line[(left + 2)*3:(left + 3)*3] == rgb
                        and line[(right - 3)*3:(right - 2)*3] == rgb)
        if side_gutters or line.count(rgb) >= 48:
            # Take only pixel-aligned matches.
            indices = [i // 3 for i in range(0, len(line), 3) if line[i:i + 3] == rgb]
            if indices:
                top = row if top is None else top
                last = row
                left, right = min(left, indices[0]), max(right, indices[-1] + 1)
                continue
        # A one-pixel internal action border is not the end of the card.
        # Distinct cards still have the real layout's wider inter-card gap.
        if top is not None and row < height and row - last <= 2:
            continue
        if top is not None and last - top + 1 >= 48:
            result.append((x + left, y + top, right - left, last - top + 1))
        top = None
        left, right = width, 0
    return result


def focus_on_content(args, env, card, color):
    x, y, width, height = card
    # The independent close button is in the rightmost 40 pixels.
    _, _, pixels = ppm(args, env, f"{x + 5},{y + 3} {width - 50}x{height - 6}")
    rgb = bytes(color)
    return sum(pixels[i:i + 3] == rgb for i in range(0, len(pixels), 3)) >= 25
