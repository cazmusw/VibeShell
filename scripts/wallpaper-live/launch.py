"""CLI called without a shell. Never mount or run anything from the project directory."""
import argparse
import json
import os
import resource
import sys
import tempfile
from pathlib import Path, PurePosixPath
from assets import fingerprint, snapshot

def config_home():
    return Path(os.environ.get("XDG_CONFIG_HOME") or Path.home() / ".config") / "mosaic-shell" / "web-permissions"

def grant_file(manifest):
    import hashlib
    name = hashlib.sha256(os.fsencode(manifest.resolve())).hexdigest()
    return config_home() / name

def permitted(path, digest):
    try:
        return not path.is_symlink() and path.read_text("ascii") == digest
    except OSError:
        return False

def sealed_file(data):
    import fcntl
    fd = os.memfd_create("mosaic-resource", os.MFD_ALLOW_SEALING)
    with os.fdopen(os.dup(fd), "wb") as w:
        w.write(data)
    os.lseek(fd, 0, os.SEEK_SET)
    fcntl.fcntl(fd, fcntl.F_ADD_SEALS, fcntl.F_SEAL_WRITE | fcntl.F_SEAL_GROW | fcntl.F_SEAL_SHRINK | fcntl.F_SEAL_SEAL)
    os.set_inheritable(fd, True)
    return str(fd)

def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("action", choices=["classify","trust","revoke","trusted","permission-path","run"])
    parser.add_argument("manifest", type=Path)
    parser.add_argument("width", nargs="?", type=int, default=960)
    parser.add_argument("height", nargs="?", type=int, default=540)
    parser.add_argument("fps", nargs="?", type=int, default=15)
    p=parser.parse_args()
    permission=grant_file(p.manifest)
    if p.action=="permission-path":
        print(permission); return
    if p.action=="revoke":
        permission.unlink(missing_ok=True)
        return
    kind, entry, files=snapshot(p.manifest, inspect_only=p.action=='classify')
    if p.action=="classify":
        print(kind);return
    digest=fingerprint(files)
    if p.action=="trust":
        if kind!="web": raise ValueError("Only Web projects require script permission")
        permission.parent.mkdir(mode=0o700,parents=True,exist_ok=True)
        with tempfile.NamedTemporaryFile(mode="w",dir=permission.parent,delete=False) as f:
            f.write(digest); f.flush(); os.fsync(f.fileno())
        os.replace(f.name,permission);return
    if kind=="web" and not permitted(permission,digest):
        raise ValueError("Web project not authorised or changed. Review it and authorise this version in Wallpaper Library.")
    if p.action=="trusted": return
    if not (1<=p.width<=8192 and 1<=p.height<=8192 and p.width*p.height<=8294400 and 1<=p.fps<=120):
        raise ValueError("Live rendering exceeds 4K pixel, 8192 edge or 120 FPS budget")
    electron=os.environ["MOSAIC_BROWSER_EXEC"]
    bwrap=os.environ["MOSAIC_BROWSER_BWRAP"]
    closure=Path(os.environ["MOSAIC_BROWSER_CLOSURE"]).read_text().splitlines()
    fonts=os.environ["MOSAIC_BROWSER_FONTS"]
    argv=[bwrap,"--unshare-all","--new-session","--die-with-parent","--cap-drop","ALL","--clearenv",
         "--setenv","HOME","/home/wallpaper","--setenv","XDG_RUNTIME_DIR","/run/private",
         "--setenv","FONTCONFIG_FILE",fonts,"--setenv","LANG","C.UTF-8",
         "--dir","/home/wallpaper","--perms","0700","--dir","/run/private","--proc","/proc","--dev","/dev",
         "--size","268435456","--tmpfs","/tmp","--dir","/app","--dir","/control","--dir","/assets"]
    for store in closure:
        if not store.startswith("/nix/store/"):raise ValueError("Unexpected browser closure")
        argv+=["--ro-bind",store,store]
    driver=Path(__file__).with_name("main.cjs").resolve()
    argv+=["--ro-bind",str(driver),"/app/driver.cjs"]
    directories=set()
    for name in sorted(files):
        for d in reversed(PurePosixPath(name).parents):
            if str(d)!="." and d not in directories:
                directories.add(d); argv+=["--dir","/assets/"+str(d)]
        argv+=["--ro-bind-data",sealed_file(files[name]),"/assets/"+name]
    cfg={"entry":entry,"files":dict.fromkeys(files,True),"width":p.width,"height":p.height,"fps":p.fps}
    argv+=["--ro-bind-data",sealed_file(json.dumps(cfg).encode()),"/control/config.json",
        "--chdir","/home/wallpaper",electron,"--ozone-platform=headless","--disable-gpu",
        "--disable-background-networking","--disable-extensions","--disable-sync","--disable-component-update",
        "--js-flags=--max-old-space-size=96","--window-size=%s,%s"%(p.width,p.height),"/app/driver.cjs"]
    resource.setrlimit(resource.RLIMIT_CORE,(0,0))
    resource.setrlimit(resource.RLIMIT_FSIZE,(64*1024*1024,64*1024*1024))
    os.nice(7)  # Interactive applications take scheduling priority over Web wallpapers.
    os.execv(bwrap,argv)

if __name__=="__main__":
    try: main()
    except (OSError,ValueError,TypeError,KeyError,RecursionError) as e:
        print(str(e),file=sys.stderr);sys.exit(1)
