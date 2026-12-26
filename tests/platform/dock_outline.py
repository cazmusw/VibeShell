"""Real GTK pixel oracle for the two-sided bottom Dock plate (private seat)."""
import argparse
import json
import math
from pathlib import Path
import subprocess as sp

from dock_audit_seat import audit_args, audit_seat, wait_for

INK = bytes.fromhex("126cae")


def run(s):
    for i in range(1, 8):
        s.add(i)
    s.ctl("config", "set", "dock.show_utilities=false\ndock.bottom_margin=12\n"
          "dock.icon_size=52\ndock.icon_visual_percent=100\ndock.corner_radius=18\n"
          "dock.background_color='#126cae'\ndock.transparency_percent=0\n"
          "dock.magnification=true\ndock.hover.zoom_percent=90\n"
          "dock.hover.background_percent=0\ndock.hover.cards_enabled=false\n"
          "dock.hover.grow_ms=0\ndock.hover.shrink_ms=0\ngeneral.reduced_motion=false")
    s.move(10, 100)

    def still():
        state = s.state()
        return state if not state['animation_active'] and state['max_scale'] == 1. else None

    def shot():
        # Always inspect real output pixels, not grim -s1's interpolation on
        # fractional output scales. Convert measured coordinates to logical
        # units so the same exact geometry assertions work on every scale.
        h = min(220, s.height)
        top = s.height - h
        ppm = sp.check_output([s.args.grim, '-t', 'ppm', '-s', str(s.scale), '-g',
                              f'0,{top} {s.width}x{h}', '-'], env=s.env, timeout=4)
        magic, size, maximum, data = ppm.split(b'\n', 3)
        width, physical_h = map(int, size.split())
        assert magic == b'P6' and maximum == b'255' and len(data) == width*physical_h*3
        return top, h, width, physical_h, data

    def plate(frame, x):
        top, h, width, physical_h, data = frame
        sx, sy = width / s.width, physical_h / h
        col = min(width - 1, math.floor((x + 0.5) * sx))
        rows = [y for y in range(physical_h) if data[3*(width*y+col):3*(width*y+col)+3] == INK]
        return (top+min(rows)/sy, top+max(rows)/sy) if rows else None

    def solid_plate_row(tile, plate_bottom, frame):
        # Exact body ink in a physical interior scanline. At fractional scale
        # the previous strip seams darkened regularly spaced pixels even in
        # the opaque interior. No relaxed RGB threshold can hide such seams.
        top, h, width, physical_h, data = frame
        sx, sy = width / s.width, physical_h / h
        left = math.ceil((tile[0] + 8) * sx)
        right = math.floor((tile[2] - 8) * sx)
        first = math.ceil((tile[3] - top + 1) * sy)
        last = min(physical_h, math.floor((plate_bottom - top - 1) * sy) + 1)
        count = right - left
        assert count >= 20 and last > first, ('no physical interior below the tile', tile, plate_bottom, count, first, last)
        matches, row = max((sum(data[3*(width*y+x):3*(width*y+x)+3] == INK
                                for x in range(left, right)), y) for y in range(first, last))
        assert matches / count >= 0.97, ('visible fractional strip seams', s.scale, matches, count, row)
        return {'exact_ink_pixels': matches, 'sample_pixels': count, 'physical_row': row}

    def paint_settled(fill, rim=None):
        state = still()
        if state is None:
            return None
        frame = shot()
        data = frame[-1]
        # Exact solid pixels; require a substantial area, not a few accidental
        # matches in icons. No pointer movement is allowed during these checks.
        if sum(data[i:i+3] == fill for i in range(0, len(data), 3)) < 128:
            return None
        if rim is not None and sum(data[i:i+3] == rim for i in range(0, len(data), 3)) < 20:
            return None
        return state

    wait_for(lambda: paint_settled(INK), 'idle Dock did not paint custom blue without hover')
    s.ctl('config', 'set', "dock.background_color='#a63a22'")
    wait_for(lambda: paint_settled(bytes.fromhex('a63a22')), 'idle Dock retained the old custom colour')
    s.ctl('config', 'set', "dock.background_color=''\ntheme.mode='light'\ntheme.material='solid'")
    wait_for(lambda: paint_settled(bytes.fromhex('f1f2f4'), bytes.fromhex('e3e4e8')), 'idle light theme fill/rim did not repaint')
    s.ctl('config', 'set', "theme.mode='dark'")
    wait_for(lambda: paint_settled(bytes.fromhex('1c1d21'), bytes.fromhex('2b2d33')), 'idle dark theme fill/rim did not repaint')
    s.ctl('config', 'set', "dock.background_color='#126cae'")
    baseline = wait_for(lambda: paint_settled(INK, bytes.fromhex('2b2d33')), 'idle Dock did not restore custom blue')
    rest = wait_for(lambda: b if len(b := s.boxes()) == 7 else None, 'seven GTK icons')
    idle_shot = shot()
    idle_columns = [x for x in range(s.width) if plate(idle_shot, x)]
    assert idle_columns, 'idle backdrop not painted'
    result = []
    # The actual icons/coordinates are discovered by colour, not guessed.
    for app in (1, 4, 7):
        l, t, r, b = rest[app]
        x, y = (l+r)//2, (t+b)//2
        idle = plate(idle_shot, x)
        assert idle, ('idle plate colour', app, x)
        s.move(x, y)
        wait_for(lambda: s.state()['max_scale'] > 1.8 and not s.state()['animation_active'], 'settled hover')
        live = s.boxes()[app]
        frame = shot()
        # Sample the icon's central columns. A separate solid plate rim must
        # visibly surround it; a floating icon/GTK hover backdrop alone fails.
        cols = list(range((live[0]+live[2])//2-5, (live[0]+live[2])//2+6))
        cross = [p for col in cols if (p := plate(frame, col))]
        assert cross, ('no visible plate under the magnified icon', app)
        top, bottom = min(p[0] for p in cross), max(p[1] for p in cross)
        assert top < live[1] and top < idle[0] - 4, ('upper enclosure', app, live, idle, (top, bottom))
        assert bottom >= live[3] and bottom > idle[1] + 3, ('lower enclosure', app, live, idle, (top, bottom))
        assert s.paint_extent(app, live)[0] >= int(baseline['icon_size']*1.8)-3
        # When only one end grows, neither the distant cap's position nor
        # its rounded vertical cross-sections may change.
        if app in (1, 7):
            live_columns = [col for col in range(s.width) if plate(frame, col)]
            cap = idle_columns[-1] if app == 1 else idle_columns[0]
            live_cap = live_columns[-1] if app == 1 else live_columns[0]
            assert abs(live_cap - cap) <= (0 if s.scale == 1. else 1), ('distant cap moved', cap, live_cap)
            inward = -1 if app == 1 else 1
            for distance in (2, 6, 12):
                col = cap + inward * distance
                assert plate(frame, col) == plate(idle_shot, col), ('distant cap changed curvature', app, col)
        assert all(s.state()[key] == baseline[key] for key in ('width', 'height', 'exclusive_zone', 'layout_revision'))
        solid = solid_plate_row(live, bottom, frame)
        result.append({'app': app, 'rest_tile': rest[app], 'hover_tile': live,
                       'rest_plate': idle, 'hover_plate': (top, bottom), 'solid_physical_row': solid})
        s.move(10, 100)
        wait_for(still, 'restore idle Dock')
    return {'passed': True, 'geometry': result, 'logical_size': [s.width, s.height], 'scale': s.scale, 'idle_custom_and_theme_repaint': True}


if __name__ == '__main__':
    parser = audit_args(argparse.ArgumentParser(description=__doc__))
    parser.add_argument('--report', type=Path)
    args = parser.parse_args()
    with audit_seat(args) as seat:
        result = run(seat)
        print(json.dumps(result), flush=True)
        if args.report:
            args.report.write_text(json.dumps(result, indent=2) + '\n')
