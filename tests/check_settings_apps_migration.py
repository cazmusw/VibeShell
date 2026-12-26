"""Verify the shipped external migration on a private copy of exactly three public source files.
Usage: python3 tests/check_settings_apps_migration.py CHECKOUT /path/to/nix-instantiate
No mutations of CHECKOUT; no external inputs/builds, no current system evaluation.
"""
import json
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile

PATCH=Path(__file__).resolve().parents[1]/"docs/nixos-config/settings-apps-0236db5.patch"
FILES=["flake.nix","tools/mosaic-updater/packages.nix","modules/applications/packages.nix"]
MOCK_PKGS = '''{ system, ... }:
let
  mk = name: version: { pname=name; inherit version; type="derivation";
    outPath="/nix/store/aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa-" + name + "-" + version; };
in {
  demo = mk "demo" "VER"; pinned = mk "pinned" "VER"; keep = mk "keep" "VER";
  service = mk "service" "VER"; bb-ide = mk "bb-ide" "VER";
  callPackage = _: _: mk "bb-ide" "VER"; stdenv.hostPlatform = system;
}
'''
EXPR = '''let
  pkgs = import ./stub/stable {system="x86_64-linux";};
  lib = rec {
    splitString = _: s: [ s ];
    attrByPath = path: fallback: set: builtins.foldl' (acc: k: if acc != null && builtins.hasAttr k acc then acc.${k} else fallback) set path;
    isDerivation = p: builtins.isAttrs p && p.type or "" == "derivation";
    meta.availableOn = _: _: true;
    filterAttrs = pred: set: builtins.listToAttrs (map (k:{name=k;value=set.${k};})
      (builtins.filter (k: pred k set.${k}) (builtins.attrNames set)));
    nixosSystem = args: let
      apps = import ./modules/applications/packages.nix ({
        inherit lib pkgs;
      } // args.specialArgs);
      contributed = (builtins.elemAt args.modules 1) {inherit pkgs;};
    in { inherit pkgs; config.environment.systemPackages =
      apps.environment.systemPackages ++ contributed.environment.systemPackages
      ++ [pkgs.service] ++ (if builtins.pathExists ./extra then [pkgs.demo] else []);
    };
  };
  i = rec { nixpkgs={outPath=./stub/stable; inherit lib;};
            nixpkgs-unstable={outPath=./stub/unstable;};
            vibeshell.packages.x86_64-linux.desktop-fast=pkgs.keep;
            self=(import ./flake.nix).outputs i; };
  check = i.self.mosaicSettingsAppDirect;
in {
  demo=check {name="demo";host="nixos";previousName="demo";};
  pinned=check {name="pinned";host="nixos";};
  selected=check {name="service";host="nixos";};
  choices = (i.self.mosaicPackageSearch {packages=["demo" "pinned"];});
  direct=map (v: v.pname) i.self.nixosConfigurations.nixos.config.environment.systemPackages;
  outputs=builtins.attrNames i.self.packages.x86_64-linux;
}
'''

def main(source,tool):
    with tempfile.TemporaryDirectory(prefix="mosaic-migration-check-") as tmp:
        root=Path(tmp)
        for f in FILES:
            p=root/f;p.parent.mkdir(parents=True,exist_ok=True)
            shutil.copyfile(Path(source)/f,p)
        subprocess.run(["git","apply","--check",str(PATCH)],cwd=root,check=True)
        subprocess.run(["git","apply",str(PATCH)],cwd=root,check=True)
        for f in FILES:
            subprocess.run([tool,"--parse",f],cwd=root,stdout=subprocess.DEVNULL,check=True)
        for f,body in {
            "settings/package-groups.nix":'{ test=["demo" "pinned" "keep"]; }',
            "versions/default.nix":'{ packages={demo={source="stable";};pinned={source="stable";expectedVersion="1";};keep={source="stable";};};}',
            "fixture.nix":EXPR,
            "stub/stable/default.nix":MOCK_PKGS.replace("VER","1.0"),
            "stub/unstable/default.nix":MOCK_PKGS.replace("VER","2.0"),
        }.items():
            (root/f).parent.mkdir(parents=True,exist_ok=True); (root/f).write_text(body)
        def run(choices):
            (root/"settings/package-sources.json").write_text(json.dumps(choices))
            return json.loads(subprocess.check_output([tool,"--eval","--strict","--json","fixture.nix"],cwd=root))
        original=run({})
        assert set(original["direct"])=={"demo","pinned","keep","bb-ide","service"}
        assert original["outputs"]==["bb-ide"] and original["demo"]["inProfile"]
        assert original["choices"]["pinned"]["protected"] and original["choices"]["pinned"]["grouped"]
        overridden=run({"demo":"unstable"})
        assert overridden["demo"]["path"].endswith("-demo-2.0") and overridden["demo"]["inProfile"]
        removed=run({"demo":"excluded","pinned":"excluded"})
        assert set(removed["direct"])=={"keep","bb-ide","service"}
        assert not any(removed["demo"][k] for k in ("declared","inProfile","retained"))
        (root/"extra").touch(); retained=run({"demo":"excluded"})
        assert not retained["demo"]["declared"] and retained["demo"]["retained"]
        print("PASS: pristine patch; 3 real Nix parses; default/overridden/excluded/otherwise-retained direct profiles; protected pins and bb-ide preserved; updater no longer exported/installed.")

if __name__=="__main__": main(*sys.argv[1:])
