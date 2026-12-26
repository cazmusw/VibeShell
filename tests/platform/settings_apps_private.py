"""Package page smoke inside the existing private bus/headless Settings fixture.
Deliberately stop at dirty-worktree source review; no Nix export or rebuild.
"""
from pathlib import Path
import subprocess
from gi.repository import GLib
from native_device_actions import ACT, CMP

EDIT = "org.a11y.atspi.EditableText"
TEXT = "org.a11y.atspi.Text"


def verify(env, ui, wait, open_page, tool):
    private = Path(env["XDG_RUNTIME_DIR"]).parent
    assert private.name.startswith("mosaic-device-test-") and env.get("WLR_BACKENDS") == "headless"
    repo = private / "synthetic-apps"
    repo.mkdir(mode=0o700)
    (repo/"settings").mkdir()
    (repo/"flake.nix").write_text('{ outputs = {self}: {}; }\n')
    (repo/"flake.lock").write_text('{"nodes":{"root":{"inputs":{}}},"root":"root","version":7}\n')
    choices = repo/"settings/package-sources.json"
    choices.write_text("{}\n")
    for args in (["init","-q"],["add","."],["-c","user.name=Fixture","-c","user.email=fixture@example.invalid",
                 "-c","commit.gpgSign=false","commit","-qm","fixture"]):
        subprocess.run([tool("git","*-git-*/bin/git"),"-c","core.hooksPath=/dev/null",*args],
                       cwd=repo,env={**env,"GIT_CONFIG_NOSYSTEM":"1"},check=True)
    original = '{"fixture-app":"unstable"}\n'
    choices.write_text(original)
    def edit(names,value):
        bus,p=ui.target(names,EDIT,{})
        assert ui.call(bus,p,EDIT,"SetTextContents",GLib.Variant("(s)",(value,)))
    def contents(names):
        bus,p=ui.target(names,TEXT,{})
        return ui.call(bus,p,TEXT,"GetText",GLib.Variant("(ii)",(0,-1)))

    def bounds(names):
        b,p=ui.target(names,CMP,{})
        return ui.call(b,p,CMP,"GetExtents",GLib.Variant("(u)",(1,)))
    confirm=("Confirm change and rebuild","Подтвердить изменение и пересборку")
    trust=("Use the reviewed source in the shared Nix store","Разрешить экспорт проверенной копии в Nix store")
    review=("Changes for review","Проверяемые изменения")
    open_page("installed")
    root_field=("Trusted NIXOS-CONFIG checkout","Доверенная копия NIXOS-CONFIG")
    bus,entry=ui.target(root_field,EDIT,{})
    wait(lambda:ui.call(bus,entry,TEXT,"GetText",GLib.Variant("(ii)",(0,-1)))==str(private/"synthetic-nixos"))
    edit(root_field,"")
    ui.press(("Inventory","В конфигурации"))
    wait(lambda:ui.has(("Enter a trusted NIXOS-CONFIG checkout path.","Укажите путь к доверенной копии NIXOS-CONFIG.")))
    assert not ui.find(confirm,ACT) and not ui.find(trust,ACT)
    def geometry():
        a,b,c=bounds(review),bounds(trust),bounds(confirm)
        # Compare dimensions and relative vertical positions, not absolute
        # coordinates: the real outer scroller may bring a focused row into view.
        return (a[2:],b[2:],c[2:],b[1]-a[1],c[1]-b[1])
    before=geometry()
    edit(("Trusted NIXOS-CONFIG checkout","Доверенная копия NIXOS-CONFIG"),str(repo))
    edit(("Catalog filter","Поиск по каталогу"),"fixture")
    ui.press(("Search Stable/Unstable","Найти в Stable/Unstable"))
    wait(lambda:"fixture-app" in contents(review) and ui.find(trust,ACT))
    assert "package-sources.json" in contents(review) and not ui.find(confirm,ACT)
    assert choices.read_text()==original
    assert geometry()==before, ("Preview state changed reserved control geometry",geometry(),before)
    ui.press(trust)
    ui.press(("Cancel","Отмена"))
    wait(lambda:ui.find(trust,ACT) and "fixture-app" in contents(review))
    assert choices.read_text()==original and not ui.find(confirm,ACT)
    # Leaving and revisiting the cached page cannot silently discard the review.
    for route in ("dock", "nixos"):
        open_page(route)
        wait(lambda:not ui.has(review))
        open_page("installed")
        wait(lambda:ui.find(trust,ACT) and "fixture-app" in contents(review))
        diagnostics=(private/"settings.log").read_text(errors="replace")
        assert "Gtk-CRITICAL" not in diagnostics and "Gdk-CRITICAL" not in diagnostics, diagnostics
    wait(lambda:ui.find(trust,ACT) and "fixture-app" in contents(review))
    edit(("Catalog filter","Поиск по каталогу"),"changed")
    wait(lambda:not ui.find(trust,ACT) and not contents(review))
    assert not ui.find(confirm,ACT) and choices.read_text()==original
    print("PASS: native Applications page, gated rebuild, exact private Git-source disclosure, consent modal cancellation, stable geometry and retained review, invalidation; never approved Nix-store export or activation.",flush=True)
