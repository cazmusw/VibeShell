"""Offline contract check; optionally compare pinned Git objects (no checkout content reads)."""
import argparse
from collections import Counter
import hashlib
import json
from pathlib import Path
import re
import subprocess


def git_tree_identity(files):
    # Recreate Git's directory records from names, file modes and existing blob ids.
    # This is an integrity/interoperability check, not a read of any upstream file.
    root = {}
    for entry in files:
        node = root
        *parents, name = entry["path"].split("/")
        for parent in parents:
            node = node.setdefault(parent, {})
        assert entry["git_mode"] in {"100644", "100755"}
        node[name] = (entry["git_mode"], bytes.fromhex(entry["git_blob"]))

    def tree(directory):
        records = []
        for name, value in directory.items():
            raw = name.encode()
            if isinstance(value, dict):
                mode, oid, order = "40000", tree(value), raw + b"/"
            else:
                mode, oid = value
                order = raw
            records.append((order, mode.encode() + b" " + raw + b"\0" + oid))
        raw_tree = b"".join(record for _, record in sorted(records))
        return hashlib.sha1(f"tree {len(raw_tree)}\0".encode() + raw_tree, usedforsecurity=False).digest()

    return tree(root).hex()


def verify(document, repository):
    files = document["files"]
    paths = {f["path"]: f["git_blob"] for f in files}
    assert git_tree_identity(files) == document["upstream"]["tree"] == "5d7557a6e5ff1b3189f6d30f8d8268328ade5c19"
    counts = document["counts"]
    assert len(files) == len(paths) == counts["tracked"] == 70
    assert all(not Path(name).is_absolute() and ".." not in Path(name).parts for name in paths)
    assert all(re.fullmatch(r"[a-f0-9]{40}", oid) for oid in paths.values())
    assert sum(p.endswith(".nix") for p in paths) == counts["nix_files"] == 49
    source_dirs = {"hosts", "modules", "overlays", "settings", "versions", "tools"}
    suffixes = {".nix", ".json", ".sh", ".py", ".xml", ".ini", ".desktop"}
    for f in files:
        p = Path(f["path"])
        candidate = str(p) == "flake.nix" or (p.parts[0] in source_dirs and p.suffix in suffixes)
        route = "source_candidate" if candidate else "controlled_lock_update" if str(p) == "flake.lock" else "outside_settings"
        assert route == f["route"], p
    assert Counter(f["route"] for f in files) == {
        "source_candidate": counts["source_candidates"],
        "controlled_lock_update": counts["controlled_lock"],
        "outside_settings": counts["outside_settings"],
    } == {"source_candidate": 58, "controlled_lock_update": 1, "outside_settings": 11}
    assert Counter(f["role"] for f in files) == {
        "configuration": 53, "updater_and_package_contract": 5, "generated_lock": 1,
        "test": 6, "project_auxiliary": 5,
    }
    assert len(document["profile"]["host_imports"]) == 7
    assert {k: len(v) for k, v in document["profile"]["family_imports"].items()} == {
        "system": 6, "hardware": 5, "desktop": 7, "applications": 8,
    }
    apps = document["applications"]
    assert len(apps["group_memberships"]) == 11
    assert sum(apps["group_memberships"].values()) == apps["group_membership_total"] == 45
    assert apps["configured_version_entries"] == 61
    if repository:
        upstream = document["upstream"]
        def git(*args):
            return subprocess.check_output(["git", "-C", str(repository), *args])
        assert git("rev-parse", upstream["commit"] + "^{tree}").decode().strip() == upstream["tree"]
        tracked = git("ls-tree", "-r", "-z", upstream["commit"])
        actual = {}
        for record in tracked.rstrip(b"\0").split(b"\0"):
            header, raw_name = record.split(b"\t", 1)
            _, obj_type, oid = header.split(b" ")
            assert obj_type == b"blob"
            actual[raw_name.decode()] = oid.decode()
        assert actual == paths
    print("70 tracked paths; 58 source candidates, 1 controlled lock, 11 outside Settings. "
          + ("Pinned Git objects match." if repository else "Pinned Git tree reproduced from metadata; checkout check not requested."))


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("upstream_checkout", type=Path, nargs="?")
    args = parser.parse_args()
    verify(json.loads(Path(__file__).with_name("inventory-0236db5.json").read_text()), args.upstream_checkout)
