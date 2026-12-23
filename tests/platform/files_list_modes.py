"""Geometry regression for real GTK Compact and List presentations, at normal scale."""


def check_list_modes(names, choose, snapshot, rect, wait):
    for title, compact in (("Компактный список", True), ("Список", False)):
        choose(title)

        def geometry():
            tree = snapshot()
            cells = {
                entry[6]: rect(path)
                for path, entry in tree.items()
                if entry[6] in names and entry[7] == 56  # TABLE_CELL
                and tree.get(entry[2][1], [None] * 8)[7] == 55  # TABLE (GtkGridView)
            }
            if all(name in cells and cells[name][2] > 0 for name in names):
                return [cells[name] for name in names]
            return None

        boxes = wait(geometry)
        print("list mode boxes:", title, boxes, flush=True)
        if compact:
            assert len({x for x, _, _, _ in boxes}) > 1, boxes  # wide desktop fixture
            assert all(20 <= h <= 30 for _, _, _, h in boxes), boxes
        else:
            assert len({x for x, _, _, _ in boxes}) == 1, boxes
            assert all(25 <= h <= 36 for _, _, _, h in boxes), boxes
            assert all(a[1] + a[3] == b[1] for a, b in zip(boxes, boxes[1:])), boxes
