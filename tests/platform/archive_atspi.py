"""Small, bounded helpers for the real GTK AT-SPI fixture.

A cache entry is not evidence that a widget belongs to the current live
window. Discover current children, then restrict each assertion to that
window's reachable object IDs.
"""

def walk_ids(start, children, budget=500):
    assert budget >= 1
    nodes=[start]
    seen={start}
    clipped=False
    for parent in nodes:
        for child in children(parent):
            if child in seen:
                continue
            if len(nodes) == budget:
                clipped=True
                continue
            nodes.append(child)
            seen.add(child)
    return seen,clipped

def scoped_entries(cache, ids):
    return [entry for entry in cache if entry[0][1] in ids]

def live_frame(root_children, cache, title):
    frames=[e[0][1] for e in scoped_entries(cache,set(root_children))
            if e[6]==title and e[7] in {16,23,69}]
    assert len(frames)<=1, f'ambiguous live frame: {title} ({len(frames)})'
    return frames[0] if frames else None

def dropdown_state(entries, field, value):
    """Match the actual collapsed combo's displayed selection and toggle.

    A matching string from an old window or a different dropdown option is
    insufficient. The dropdowns in the extraction form have explicit GTK
    accessible labels; the selector must be their own unique toggle.
    """
    by={e[0][1]:e for e in entries}
    def child_of(e,parent):
        cur=e[2][1]
        visited=set()
        while cur in by and cur not in visited:
            if cur==parent:
                return True
            visited.add(cur)
            cur=by[cur][2][1]
        return False

    pairs=[(combo,toggle)
           for combo in entries if combo[7]==11 and combo[6]==field
           for toggle in entries if toggle[7]==62 and toggle[6]==field
           and child_of(toggle,combo[0][1])]
    assert len(pairs)<=1, f'ambiguous dropdown: {field} ({len(pairs)})'
    for _,toggle in pairs:
        if any(
                e[7]==29 and e[6]==value and child_of(e,toggle[0][1])
                for e in entries):
            return toggle
    return None

def pair_member(entries, name):
    """Choose the member label from the current Archive contents, never its folder tree."""
    by={e[0][1]: e for e in entries}
    for e in entries:
        if e[7]!=29 or e[6]!=name: continue
        parent=e[2][1]; seen=set()
        while parent in by and parent not in seen:
            node=by[parent]
            if node[6]=='Archive contents': return e
            seen.add(parent); parent=node[2][1]
    return None

def pair_row(entries, name):
    """Match exactly one live native table row containing the named caption."""
    by={e[0][1]: e for e in entries}
    rows={}
    for e in entries:
        if e[7]!=29 or e[6]!=name: continue
        parent=e[2][1]; seen=set(); row=None
        while parent in by and parent not in seen:
            node=by[parent]
            if node[7]==90 and row is None: row=node
            if node[6]=='Archive contents':
                if row is not None: rows[row[0][1]]=row
                break
            seen.add(parent);parent=node[2][1]
    return next(iter(rows.values())) if len(rows)==1 else None
