"""Nonprivileged package discovery and plans; all commits/rebuilds belong to editor."""
import json
import hashlib
from functools import lru_cache
import os
from pathlib import Path
import re
import runpy
import shutil
import subprocess
import sys
import tempfile

import releases

SOURCES = "settings/package-sources.json"
PINS = "versions/updates.json"
LOCK = "flake.lock"
INPUTS = {"nixpkgs", "nixpkgs-unstable", "nixpkgs-chatgpt", "vibeshell"}
VALID = re.compile(r"[A-Za-z0-9_][A-Za-z0-9_+-]*(?:\.[A-Za-z0-9_][A-Za-z0-9_+-]*)*")
PAGE = 24
GIT = shutil.which("git") or "git"  # immutable Nix wrapper overrides this development default.
NIX = "nix"
EDITOR = None
GUARD = Path(__file__).resolve().parents[1] / 'mosaic-nixos-editor'
MAX_REQUEST = 4*1024*1024

def name(value):
    if not isinstance(value, str) or len(value) > 160 or not VALID.fullmatch(value):
        raise ValueError("Invalid package attribute (example: python3Packages.requests).")
    return value


def set_json(value):
    return json.dumps(value, indent=2, sort_keys=True, ensure_ascii=False) + "\n"


def selection(choices, pkg, info, action, configured, migrated):
    name(pkg)
    if not isinstance(choices, dict) or any(
        name(k) != k or v not in ("stable","unstable","excluded") for k,v in choices.items()
    ):
        raise ValueError("Invalid package-sources.json")
    new = choices.copy()
    choice = new.get(pkg)
    grouped = info.get("grouped", False)
    protected = info.get("protected", False)
    if action == "remove":
        if choice == "excluded":
            raise ValueError("Already excluded from the direct package list.")
        if grouped:
            if not migrated:
                raise ValueError("Group removal requires the Settings Apps migration in NIXOS-CONFIG.")
            new[pkg] = "excluded"
        elif choice:
            new.pop(pkg)
        else:
            raise ValueError("Not a direct selection: edit its owning NixOS module instead.")
    elif action == "install":
        if grouped and choice == "excluded":
            del new[pkg]  # restore original group/pin exactly
        elif protected or (configured and not choice and not grouped):
            raise ValueError("Managed by a NixOS module or a pinned build; cannot override here.")
        else:
            source = info.get("preferred")
            if source not in ("stable","unstable") or not info.get(source):
                raise ValueError("No compatible package in stable or unstable.")
            if choice == source or (grouped and not choice and configured == info[source]):
                raise ValueError("This version is already directly configured.")
            new[pkg] = source
    else:
        raise ValueError("Unknown package action.")
    return new


def update_pin(current, pkg, fields):
    if pkg not in {*releases.REPOSITORIES,"idea"} or not isinstance(current,dict):
        raise ValueError("Unknown pinned source.")
    return dict(current,**{pkg:fields})


@lru_cache(maxsize=2)
def source_guard(path):
    return runpy.run_path(str(path),run_name="mosaic_source_guard")


def command(argv, cwd, timeout=150):
    # Reuse the same bounded stdout, time limit and sanitized child environment.
    return source_guard(GUARD)["Runtime"](git=GIT).run(
        argv,cwd=cwd,limit=12*1024*1024,timeout=timeout).decode("utf-8")


class SourceReview(ValueError):
    def __init__(self, token, diff):
        super().__init__("Review uncommitted tracked sources before exporting them to the Nix store.")
        self.token=token
        self.diff=diff


def copy_sources(root,dest,consent=None):
    """Use the exact same bounds/ownership/secret guards as the packaged source editor."""
    guard=source_guard(GUARD)
    if str(root)==guard["SYSTEM_ROOT"]:
        tree=guard["official_tree"]()
        # The private EasyEffects override stays local. Use the module's
        # optional-file fallback for pure catalog evaluation.
        for rel,(data,mode) in tree.items():
            if data is None: continue
            if rel=="modules/applications/easyeffects.nix":
                data=data.replace(b"localSettings = /etc/nixos/settings/easyeffects-local.nix;",
                                  b"localSettings = ../../settings/easyeffects-local.nix;")
            out=dest/rel
            out.parent.mkdir(mode=0o700,parents=True,exist_ok=True)
            out.write_bytes(data)
            out.chmod(0o755 if mode & 0o111 else 0o644)
        return tree,None,[]
    repo=guard["Checkout"](str(root),guard["Runtime"](git=GIT))
    try:
        tree=repo.capture()
        base,changes=repo.changes(tree)
        if changes:
            manifest=[(n,mode,hashlib.sha256(data).hexdigest()) for n,(data,mode) in sorted(tree.items())]
            token=hashlib.sha256(json.dumps([str(root),base,manifest],separators=(",",":")).encode()).hexdigest()
            if token!=consent:
                pieces=[]
                for path,old,old_exec in changes:
                    new,mode=tree[path]
                    pieces.append(guard["differences"](old,new,"HEAD/"+path,"working/"+path))
                    if bool(old_exec)!=bool(mode&0o111):
                        pieces.append(f"{path}: executable {int(bool(old_exec))} → {int(bool(mode&0o111))}\n")
                diff="".join(pieces)
                if len(diff.encode())>160*1024: raise ValueError("Uncommitted source diff is too large; review and commit it separately.")
                raise SourceReview(token,diff)
    finally:
        os.close(repo.fd)
    dest.mkdir(mode=0o700,parents=True,exist_ok=True)
    for rel,(data,mode) in tree.items():
        out=dest/rel
        out.parent.mkdir(mode=0o700,parents=True,exist_ok=True)
        out.write_bytes(data); out.chmod(0o755 if mode & 0o111 else 0o644)
    return tree,base,changes


def nix(root,*args):
    return command([NIX,"--extra-experimental-features","nix-command flakes",
                    "--option","accept-flake-config","false","--option","allow-import-from-derivation","false",*args],root,timeout=300)


def evaluate(staged, output, expr=None):
    cmd=["eval","--no-write-lock-file","--no-update-lock-file","--json","path:.#"+output]
    if expr is not None: cmd.extend(("--apply",expr))
    return json.loads(nix(staged,*cmd))


def sources(stage):
    return json.loads((stage/SOURCES).read_bytes())


def package_info(stage,names):
    if not names: return {}
    if len(names)>PAGE: raise ValueError("Too many packages in one page.")
    literal=" ".join(json.dumps(name(x)) for x in names)
    return evaluate(stage,"mosaicPackageSearch",f"search: search {{ packages = [ {literal} ]; }}")


def search_page(stage,query,offset,configured):
    query=name(query.removeprefix("pkgs."))
    prefix,_,term=query.rpartition(".")
    names=evaluate(stage,"mosaicPackageSearch",f'search: search {{ prefix = "{prefix}"; }}')
    term=term.casefold()
    names=sorted({n for n in names if VALID.fullmatch(n) and "." not in n and term in n.casefold()},
                 key=lambda n:(n.casefold()!=term,not n.casefold().startswith(term),len(n),n.casefold(),n))
    keys=[f"{prefix}.{n}" if prefix else n for n in names[offset:offset+PAGE]]
    info=package_info(stage,keys)
    rows=[]
    selected=sources(stage)
    for k in keys:
        i=info[k]
        if i.get("stable") or i.get("unstable") or k in selected:
            rows.append(dict(name=k,configured=configured.get(k,{}).get("version",""),**i))
    return dict(rows=rows,offset=offset,total=len(names))


def newer(new,old,key):
    if not isinstance(new,str) or not new or new==old: return False
    if key=="mosaic-shell-tools": return True
    def vk(s):
        return [(1,int(x)) if x.isdigit() else (0,x) for x in re.findall("[0-9]+|[a-z]+",s.lower())]
    return vk(new)>vk(old)


def catalog(stage):
    return evaluate(stage,"mosaicUpdaterCatalog")


def notify(message):
    print(json.dumps({"stage":message},ensure_ascii=False),flush=True)


def editor(request):
    if not EDITOR: raise RuntimeError("The packaged NixOS editor is not available.")
    # No shell, no elevation, and no system switch here. Privilege/validation belongs to D.
    with subprocess.Popen([EDITOR],stdin=subprocess.PIPE,stdout=subprocess.PIPE,stderr=subprocess.DEVNULL) as child:
        child.stdin.write((json.dumps(request)+"\n").encode())
        child.stdin.close()
        final=None
        while raw:=child.stdout.readline(MAX_REQUEST*2+1):
            if len(raw)>MAX_REQUEST*2 or final is not None:
                raise ValueError("Invalid editor reply.")
            obj=json.loads(raw)
            if "ok" in obj: final=obj
            elif isinstance(obj.get("stage"),str):
                try: notify(obj["stage"])
                except BrokenPipeError: pass  # do not interrupt a confirmed rebuild
            else: raise ValueError("Invalid editor frame.")
        status=child.wait()
    if not final or not final.get("ok") or status:
        raise RuntimeError(str((final or {}).get("error") or "Editor failed."))
    return final["result"]


def migrate_version(stage):
    # Missing output is normal on 0236db5; never treat it as supporting exclusions.
    if "mosaicSettingsAppsVersion" not in (stage/"flake.nix").read_text():
        return False
    if evaluate(stage,"mosaicSettingsAppsVersion") != 1:
        raise ValueError("Unsupported application migration version; do not modify this checkout.")
    return True


def inventory(stage,q,offset,conf):
    selected=sources(stage)
    filt=lambda k: q in k.casefold() or q in str(conf.get(k,{}).get("title","")).casefold()
    keys=sorted((k for k in set(conf)|set(selected) if filt(k)),key=str.casefold)
    rows=[dict(name=k, title=conf.get(k,{}).get("title",k),
               configured=conf.get(k,{}).get("version",""),source=conf.get(k,{}).get("source",""),
               choice=selected.get(k,"")) for k in keys[offset:offset+PAGE]]
    try:
        active=active_inventory(stage)
        for row in rows: row["installed"]=active.get(row["name"],"")
        for k,v in active.items():
            if k not in conf and k not in selected and filt(k): keys.append(k)
        keys.sort(key=str.casefold)
        all_rows={r["name"]:r for r in rows}
        rows=[all_rows.get(k, dict(name=k,title=conf.get(k,{}).get("title",k),
              installed=active.get(k,""),configured=conf.get(k,{}).get("version",""),
              choice=selected.get(k,""),source=conf.get(k,{}).get("source","")))
              for k in keys[offset:offset+PAGE]]
        warning=""
    except (OSError,ValueError,RuntimeError,subprocess.SubprocessError) as err:
        warning="Active generation unavailable: "+str(err)
    return dict(rows=rows,total=len(keys),offset=offset,warning=warning)


def editor_preview(root,host,target,old,new,source,snapshot):
    guard=source_guard(GUARD)
    if str(root)==guard["SYSTEM_ROOT"]:
        if target!=SOURCES:
            raise ValueError("Use a trusted Git checkout for lock or upstream pin updates.")
        args=dict(root=str(root),host=host,path=target,revision=guard["digest"](old.encode()),text=new)
        result=editor(dict(op="package-preview",**args))
        expected=guard["system_token"](snapshot[0],new.encode(),guard["Runtime"]())
        if result["token"] != expected:
            raise ValueError("System sources changed. Review the catalog again.")
        return dict(plan=dict(args,token=result.pop("token")),**result)
    current=editor(dict(op="read",root=str(root),path=target))
    if current["text"] != old: raise ValueError("Source changed during preparation. Refresh.")
    args=dict(root=str(root),host=host,path=target,revision=current["revision"],text=new)
    if source: args["input"]=source
    result=editor(dict(op="preview",**args))
    # Do not present an effect checked against different siblings/HEAD/index than
    # the editor captured. Reuse its exact token, including running/boot profiles.
    tree,base,changes=snapshot
    expected,_=source_guard(GUARD)["preview"](tree,args,str(root),base,changes,
                                               result["current_generation"],result["boot_generation"])
    if expected["token"] != result["token"]:
        raise ValueError("A source or Git baseline changed during package validation. Refresh and review again.")
    return dict(plan=dict(args,token=result["token"]),diff=result["diff"],
                store_warning=result.get("store_warning",""),included_changes=result.get("included_changes",[target]),
                current_generation=result.get("current_generation",""),boot_generation=result.get("boot_generation",""))


def direct_membership(stage,k,host,previous=None):
    # Only emit strings validated as identifiers or exact canonical store paths.
    previous=previous or {}
    path=previous.get("path","")
    pname=previous.get("pname","")
    if path and not re.fullmatch(r"/nix/store/[a-z0-9]{32}-[A-Za-z0-9+._?=-]+",path):
        raise ValueError("Invalid store identity.")
    if pname and not re.fullmatch(r"[a-zA-Z0-9._+@=-]{1,180}",pname):
        raise ValueError("Unsupported package identity; review the declaration manually.")
    fields={"name":name(k),"host":name(host),"previousPath":path,"previousName":pname}
    expr="probe: probe { "+" ".join(f"{key} = {json.dumps(value)};" for key,value in fields.items())+" }"
    return evaluate(stage,"mosaicSettingsAppDirect",expr)


def prepare(stage,root,host,action,k,conf,snapshot):
    before=conf.get(k,{})
    source=None
    if action in ("install","remove"):
        target=SOURCES
        old=(stage/target).read_bytes().decode("utf-8")
        info=package_info(stage,[k])[k]
        migrated=migrate_version(stage)
        values=selection(json.loads(old),k,info,action,before.get("version",""),migrated)
        original=direct_membership(stage,k,host) if migrated else None
        new=set_json(values).replace("\n","\r\n" if "\r\n" in old else "\n")
        (stage/target).write_text(new)
        after=catalog(stage).get(k,{})
        if action=="install" and k in values and after.get("version")!=info[values[k]]:
            raise ValueError("The staged catalog does not select the proposed version.")
        if migrated:
            resolved=direct_membership(stage,k,host,original)
            if action=="install" and not (resolved["declared"] and resolved["inProfile"]):
                raise ValueError("The chosen package is not in the staged direct system profile.")
            if action=="remove" and (resolved["declared"] or resolved["retained"]):
                raise ValueError("Another NixOS module retains the application in the direct system profile; edit its owning declaration.")
        # Dependencies and separate per-user profiles can still retain an application.
        effect="Group/direct selection only; other modules or dependencies can retain the package." if action=="remove" else f"{k} → {after.get('version','')} ({after.get('source','')})"
    elif action=="update":
        if not before or sources(stage).get(k)=="excluded": raise ValueError("No configured update source.")
        source=before.get("source")
        if source=="upstream":
            if k not in {*releases.REPOSITORIES,"idea"}: raise ValueError("Unsupported pinned release.")
            target=PINS
            old=(stage/target).read_bytes().decode("utf-8")
            release=releases.upstream(k)
            if not newer(release.version,before.get("version",""),k): raise ValueError("No newer upstream release.")
            fields=releases.pin(k,release,lambda *args:nix(stage,*args))
            new=set_json(update_pin(json.loads(old),k,fields)).replace("\n","\r\n" if "\r\n" in old else "\n"); (stage/target).write_text(new)
            if catalog(stage).get(k,{}).get("version") != release.version:
                raise ValueError("The staged catalog did not resolve the proposed release.")
            effect="Verified release pin: "+k+" → "+release.version
            source=None
        elif source in INPUTS:
            target=LOCK
            old=(stage/target).read_bytes().decode("utf-8")
            nix(stage,"flake","update","--flake","path:.",source)
            new=(stage/target).read_bytes().decode("utf-8")
            after=catalog(stage).get(k,{}).get("version","")
            if not newer(after,before.get("version",""),k): raise ValueError("No newer version in this input.")
            effect=f"All packages following {source} may change. {k}: {before.get('version','')} → {after}"
        else: raise ValueError("This package is not owned by an updatable input.")
    else: raise ValueError("Unknown plan.")
    if new==old: raise ValueError("No change.")
    return dict(effect=effect,**editor_preview(root,host,target,old,new,source,snapshot))


def handle(request):
    op=request["op"]
    if op=="apply":
        plan=request.get("plan",{})
        if request.get("confirmed") is not True: raise ValueError("Explicit confirmation required.")
        if not isinstance(plan,dict) or plan.get("path") not in {SOURCES,PINS,LOCK} or "token" not in plan:
            raise ValueError("Not an application preview.")
        keys={"root","host","path","revision","text","token"}
        if plan["path"]==LOCK:
            if plan.get("input") not in INPUTS: raise ValueError("Unknown input.")
            keys.add("input")
        if set(plan)!=keys: raise ValueError("Invalid application preview.")
        op="package-write" if plan["root"]=="/etc/nixos" else "apply"
        return editor(dict(plan,op=op,confirmed=True))
    if op not in ("inventory","search","check","prepare"): raise ValueError("Unknown application operation.")
    raw=request.get("root","")
    if not isinstance(raw,str) or not raw or not Path(raw).is_absolute():
        raise ValueError("Enter the full path of a trusted NIXOS-CONFIG checkout.")
    root=Path(raw)
    if str(root)!=raw: raise ValueError("Choose the absolute canonical checkout path.")
    if root==Path("/") or not root.is_dir(): raise ValueError("Select the Git checkout, not a system root.")
    host=name(request.get("host","nixos"))
    if raw=="/etc/nixos" and (host!="nixos" or (op=="prepare" and request.get("action")=="update")):
        raise ValueError("Use a trusted Git checkout for other hosts, upstream pins or lock updates.")
    offset=request.get("offset",0)
    if type(offset)!=int or not 0<=offset<=100000: raise ValueError("Invalid offset.")
    query=request.get("query","")
    if not isinstance(query,str) or len(query)>160: raise ValueError("Invalid filter.")
    with tempfile.TemporaryDirectory(prefix="mosaic-settings-apps-") as tmp:
        stage=Path(tmp)/"source"
        try:
            snapshot=copy_sources(root,stage,request.get("sourceConsent"))
        except SourceReview as review:
            return dict(sourceReview=review.token,diff=review.diff)
        conf=catalog(stage)
        if op=="inventory": return inventory(stage,query.casefold(),offset,conf)
        if op=="search": return search_page(stage,query,offset,conf)
        if op=="check": return check(stage,query,offset,conf)
        return prepare(stage,root,host,request["action"],name(request["name"]),conf,snapshot)


NIX_STORE = "nix-store"
NIX_OUTPUTS=re.compile(r"-(?:bin|out|dev|doc|man|lib|info|steamcompattool)$")
VERSION_PARTS=re.compile(r"[0-9]+|[a-z]+")
def package_parts(path):
    store_name = Path(path).name.partition("-")[2]
    match = re.fullmatch(r"(.+?)-((?:[0-9]|GE-Proton).*)", store_name)
    return (match[1], NIX_OUTPUTS.sub("", match[2])) if match else None


def version_key(version):
    return tuple((1, int(part)) if part.isdigit() else (0, part)
                 for part in VERSION_PARTS.findall(version.lower()))


def active_inventory(root):
    paths = command([NIX_STORE,"--query","--references",str(Path("/run/current-system/sw").resolve())], root, timeout=30).splitlines()
    try:
        profile = json.loads(nix(root,"profile","list","--json"))
        elements = profile.get("elements", {})
        for elem in (elements.values() if isinstance(elements, dict) else elements):
            if elem.get("active", True):
                paths.extend(elem.get("storePaths", []))
    except (RuntimeError, ValueError, subprocess.TimeoutExpired):
        pass
    installed = {}
    for path in paths:
        parsed = package_parts(path)
        if parsed:
            name, version = parsed
            if name not in installed or version_key(version) > version_key(installed[name]):
                installed[name] = version
    # Proton is a dependency of the wrapper, outside the profile's direct references.
    runner = Path("/run/current-system/sw/bin/mosaic-umu-run")
    if runner.is_file():
        match = re.search(r"/nix/store/[a-z0-9]+-proton-ge-bin-(GE-Proton[^/\s]+?)-steamcompattool",
                          runner.read_text(errors="replace"))
        if match:
            installed["proton-ge-bin"] = match[1]
    # VibeShell uses a Git revision rather than a semver in the flake catalog.
    if "mosaic-shell-tools" in installed:
        try:
            with Path("/etc/mosaic-updater/catalog.json").open() as fp:
                current=json.load(fp)
            if isinstance(current["mosaic-shell-tools"]["version"],str):
                installed["mosaic-shell-tools"]=current["mosaic-shell-tools"]["version"]
        except (OSError,ValueError,TypeError,KeyError):
            pass
    return installed



def check(stage,query,offset,conf):
    """Check all relevant sources once. GTK can locally page the resulting rows."""
    import concurrent.futures
    choices=sources(stage)
    applicable={k:v for k,v in conf.items() if choices.get(k)!="excluded" and
                (query.casefold() in k.casefold() or query.casefold() in v.get("title","").casefold())}
    latest={}
    failures={}
    inputs=sorted({v.get("source","") for v in applicable.values()} & INPUTS)
    pinned={k for k,v in applicable.items() if v.get("source")=="upstream"}
    def fetch(k):
        if k not in {*releases.REPOSITORIES,"idea"}: raise ValueError("No supported upstream.")
        return releases.upstream(k).version
    with concurrent.futures.ThreadPoolExecutor(max_workers=3) as pool:
        futures={k:pool.submit(fetch,k) for k in pinned}
        if inputs:
            notify("Checking locked Nix inputs in an isolated copy…")
            try:
                nix(stage,"flake","update","--flake","path:.",*inputs)
                latest.update({k:v.get("version","") for k,v in catalog(stage).items()
                               if applicable.get(k,{}).get("source") in INPUTS})
            except (OSError,ValueError,subprocess.SubprocessError,RuntimeError) as err:
                failures.update({k:str(err) for k,v in applicable.items() if v.get("source") in inputs})
        for k,fut in futures.items():
            try: latest[k]=fut.result()
            except (OSError,ValueError,KeyError,TypeError,RuntimeError,IndexError) as err:
                failures[k]=str(err)
    rows=[]
    for k,data in applicable.items():
        old=data.get("version","")
        candidate=latest.get(k,"")
        if not candidate and k not in failures:
            failures[k]="No version returned by the configured source."
        if (candidate and newer(candidate,old,k)) or k in failures:
            rows.append(dict(name=k,title=data.get("title",k),configured=old,latest=candidate,
                             source=data.get("source",""),error=failures.get(k,"")))
    rows.sort(key=lambda row:row["name"].casefold())
    if len(rows)>1200: raise ValueError("Too many updates; narrow the package filter.")
    return dict(rows=rows,offset=0,total=len(rows),checked=len(applicable),
                failed=len(failures),updates=sum(not r["error"] for r in rows))


def main():
    try:
        data=sys.stdin.buffer.read(MAX_REQUEST+1)
        if len(data)>MAX_REQUEST: raise ValueError("Request exceeds limit.")
        result=handle(json.loads(data))
        print(json.dumps(dict(ok=True,result=result),ensure_ascii=False),flush=True)
    except (OSError,ValueError,TypeError,KeyError,IndexError,RuntimeError,subprocess.SubprocessError) as err:
        # Never echo third-party stderr, command arguments, or malformed source bytes.
        msg=str(err) if type(err) in (ValueError,RuntimeError) else "Trusted configuration, package metadata or required tool unavailable."
        print(json.dumps(dict(ok=False,error=msg),ensure_ascii=False),flush=True)
        return 1
    return 0
