"""Exercise real Nix search/eval + application→editor transaction, never activate a host.
Usage: python3 tests/check_settings_apps_transaction.py /path/to/nix
The evaluated flake is synthetic and has no remote inputs. Only the system-build
and running/boot profile observations are substituted; output is already active.
"""
import json
from pathlib import Path
import runpy
import shutil
import subprocess
import sys
import tempfile
from unittest.mock import patch

ROOT=Path(__file__).resolve().parents[1]
sys.path.insert(0,str(ROOT/"scripts/settings_apps"))
import apps

FLAKE='''{
  inputs = {};
  outputs = {self}: let
    choices = builtins.fromJSON (builtins.readFile ./settings/package-sources.json);
    in {
      mosaicUpdaterCatalog = builtins.mapAttrs (n: source: {title=n;version="2"; inherit source;}) choices;
      mosaicPackageSearch = {prefix ? "",packages ? null}: if packages == null then ["demo" "other"]
        else builtins.listToAttrs (map (n: {name=n; value={stable="1";unstable="2";preferred="unstable";protected=false;grouped=false;};}) packages);
      mosaicSettingsAppsVersion=1;
      mosaicSettingsAppDirect = {name,host,previousPath ? "",previousName ? ""}: {
        path="";pname=name;inProfile=choices ? ${name};retained=choices ? ${name};declared=choices ? ${name};
      };
    };
}
'''

def main(nix):
    guard=runpy.run_path(str(ROOT/"scripts/mosaic-nixos-editor"))
    with tempfile.TemporaryDirectory(prefix="mosaic-settings-real-integration-") as tmp:
        root=Path(tmp)/"source # with spaces"; root.mkdir()
        (root/"settings").mkdir()
        settings=root/apps.SOURCES
        settings.write_text("{}\n")
        (root/"flake.nix").write_text(FLAKE)
        (root/"flake.lock").write_text('{"nodes":{"root":{"inputs":{}}},"root":"root","version":7}\n')
        subprocess.run(["git","init","-q"],cwd=root,check=True)
        subprocess.run(["git","add","."],cwd=root,check=True)
        subprocess.run(["git","-c","user.name=Fixture","-c","user.email=fixture@example.invalid","commit","-qm","fixture"],cwd=root,check=True)
        calls=[]
        runtime=guard["Runtime"](git=shutil.which("git"),report=calls.append)
        already="/nix/store/"+"b"*32+"-nixos-system-fixture"
        runtime.active_system=lambda:already
        runtime.boot_profile=lambda:already
        runtime.boot_id=lambda:"00000000-0000-4000-8000-000000000001"
        def no_switch(*_): raise AssertionError("must not request activation for verified no-op")
        runtime.activate=no_switch
        runtime.ensure_activation=no_switch
        def prepare(stage,path,host):
            assert path==apps.SOURCES and host=="nixos"
            assert apps.catalog(stage)["demo"]["version"]=="2"
            assert apps.direct_membership(stage,"demo",host)["inProfile"]
            return "/nix/store/"+"a"*32+"-source",already
        runtime.prepare=prepare
        request=dict(root=str(root),host="nixos")
        with patch.object(apps,"NIX",str(Path(nix).resolve())),patch.object(apps,"editor",lambda q:guard["handle"](q,runtime)):
            assert apps.handle(dict(request,op="search",query="dem"))["rows"][0]["unstable"]=="2"
            p=apps.handle(dict(request,op="prepare",action="install",name="demo"))
            assert settings.read_text()=="{}\n"
            assert p["current_generation"]==already and p["boot_generation"]==already
            assert p["included_changes"]==[apps.SOURCES] and "public" in p["store_warning"]
            assert "unstable" in p["diff"] and p["plan"]["token"]
            done=apps.handle(dict(op="apply",confirmed=True,plan=p["plan"]))
            assert done["activated"] is False and done["already_active"] is True
            assert json.loads(settings.read_text())=={"demo":"unstable"}
            assert not (root/".git"/guard["Recovery"].filename).exists()
            pending=apps.handle(dict(request,op="prepare",action="remove",name="demo"))
            assert "sourceReview" in pending and "demo" in pending["diff"]
            p=apps.handle(dict(request,op="prepare",action="remove",name="demo",sourceConsent=pending["sourceReview"]))
            assert p["included_changes"]==[apps.SOURCES] and "HEAD/" in p["diff"] and "working/" in p["diff"]
        print("PASS: real Nix search/temporary source plan + source guard + D full diff/consent + no-op activation result + stored selection, explicit dirty-source review on next operation; no authorization, switch or host checkout access.")
if __name__=="__main__": main(sys.argv[1])
