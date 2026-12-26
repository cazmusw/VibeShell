"""Opt-in live GTK test. Private bus, headless output, synthetic Git only; NEVER apply."""
import subprocess
from pathlib import Path
from gi.repository import GLib
from native_device_actions import ACT, CMP

EDIT = "org.a11y.atspi.EditableText"
TEXT = "org.a11y.atspi.Text"


def verify(env, ui, wait, open_page, tool):
    root = Path(env["XDG_RUNTIME_DIR"]).parent
    assert root.name.startswith("mosaic-device-test-") and env.get("WLR_BACKENDS") == "headless"
    repo = root / "synthetic-nixos"
    repo.mkdir(mode=0o700)
    flake = repo / "flake.nix"
    old = '{ description = "Synthetic fixture"; outputs = { self }: {}; }\n'
    new = old.replace("Synthetic fixture", "Preview-only fixture")
    flake.write_text(old)
    (repo / "flake.lock").write_text('{"nodes":{"root":{"inputs":{}}},"root":"root","version":7}\n')
    host = repo / "hosts/nixos/default.nix"
    host.parent.mkdir(parents=True)
    host.write_text("{ ... }: {\n  imports = [\n  ];\n}\n")
    module = repo/"modules/system/locale.nix"
    module.parent.mkdir(parents=True)
    module.write_text('{ ... }: { i18n.defaultLocale = "nl_NL.UTF-8"; time.timeZone = "Europe/Amsterdam"; }\n')
    git = tool("git", "*-git-*/bin/git")
    for args in (["init","-q"], ["add","--","flake.nix","flake.lock","hosts/nixos/default.nix","modules/system/locale.nix"],
                 ["-c","user.name=Fixture","-c","user.email=fixture@localhost",
                  "-c","commit.gpgSign=false","commit","-qm","isolated fixture"]):
        subprocess.run([git,"-c","core.hooksPath=/dev/null",*args],cwd=repo,env={**env,"GIT_CONFIG_NOSYSTEM":"1"},check=True)
    # No operation will activate the generation. The only invocation of the apply
    # button opens a confirmation modal, whose cancel action is exercised below.
    def edit(names, value):
        owner, object_ = ui.target(names, EDIT, {})
        assert ui.call(owner, object_, EDIT, "SetTextContents", GLib.Variant("(s)",(value,)))
    def raw(names):
        owner, object_ = ui.target(names, TEXT, {})
        return ui.call(owner, object_, TEXT, "GetText", GLib.Variant("(ii)",(0,-1)))
    def bounds(names):
        owner, object_ = ui.target(names,CMP,{})
        return ui.call(owner,object_,CMP,"GetExtents",GLib.Variant("(u)",(1,)))
    root_name=("Git checkout (absolute path)","Рабочая копия Git (полный путь)")
    source=("Editable source text","Редактируемый исходный текст")
    diff=("Diff: removed and added lines","Различия: удалённые и добавленные строки")
    apply=("Rebuild and apply…","Пересобрать и применить…")
    open_page("nixos")
    assert raw(root_name)=="/etc/nixos"
    edit(root_name,str(repo))
    # Simulate the remembered directory and enter through a normal settings page.
    remembered = root/"config/mosaic-settings/nixos-directory"
    remembered.parent.mkdir(parents=True,exist_ok=True)
    remembered.write_text(str(repo))
    open_page("language")
    wait(lambda:ui.has(("Nederlands (Nederland) · исходное","Nederlands (Nederland) · default")))
    open_page("nixos")
    ui.press(("Load preferences","Загрузить настройки"))
    wait(lambda:ui.has(("Record","Записать")))
    assert (root/"config/mosaic-settings/nixos-directory").read_text()==str(repo)
    ui.press(("Packages","Пакеты"))
    wait(lambda:ui.find(("Applications and package versions","Приложения и версии пакетов"),ACT))
    ui.press(("Language & time","Язык и время"))
    wait(lambda:ui.has(("System locale","Язык системы"),prefix=True))
    ui.press(("Services","Службы"))
    wait(lambda:ui.has(("Printing","Печать")))
    open_page("language")
    ui.press(("Русский (Россия)",))
    wait(lambda:ui.has(("Changes pending.","Изменения ожидают записи.")))
    open_page("datetime")
    ui.press(("Record","Записать"))
    install=("Record and install","Записать и установить")
    wait(lambda:ui.has(install))
    wait(lambda:ui.has(("Current Mosaic and desktop preferences","Текущие настройки Mosaic и рабочего стола"),prefix=True,suffix="Русский (Россия)"))
    ui.press(("Cancel","Отмена"))
    wait(lambda:not ui.has(install))
    assert "Mosaic" not in host.read_text()
    open_page("nixos")
    ui.press(("Load preferences","Загрузить настройки"))
    wait(lambda:ui.has(("Selecting the default removes the override.","Выбор исходного значения снимает переопределение.")))
    # The existing language test intentionally uses offline file monitoring.
    stop = root/"run/stop-shell-fixture"
    stop.touch()
    wait(lambda:not stop.exists())
    print("PASS: automatic profile load, language selection, cross-page review and cancellation",flush=True)
    ui.press(("Advanced · Git sources","Дополнительно · исходники Git"))
    ui.press(("Open configuration","Открыть конфигурацию"))
    ui.press(("Open selected file","Открыть выбранный файл"))
    wait(lambda:raw(source)==old)
    ui.press(("Nix literal controls","Редактор простых параметров Nix"))
    ui.press(("Read settings from draft","Прочитать параметры черновика"))
    field=("String setting value","Строковое значение параметра")
    wait(lambda:raw(field)=="Synthetic fixture")
    edit(field,"Preview-only fixture")
    ui.press(("Preview value change","Предпросмотр изменения значения"))
    wait(lambda:ui.has(("Declared string: description · \"Synthetic fixture\" → \"Preview-only fixture\"",
                        "Объявленная строка: description · \"Synthetic fixture\" → \"Preview-only fixture\"")))
    assert raw(source)==old and flake.read_text()==old
    ui.press(("Write value to draft","Внести значение в черновик"))
    wait(lambda:raw(source)==new)
    assert not ui.find(apply,ACT)
    open_page("dock")
    wait(lambda:not ui.has(source))
    ui.press(("Preview: Icon size","Предпросмотр: Размер значков"))
    play=("Play example","Показать действие")
    wait(lambda:ui.has(play)); before=bounds(play)
    ui.press(play); assert bounds(play)==before
    ui.press(("Close","Закрыть"))
    open_page("nixos");wait(lambda:raw(source)==new)
    ui.press(("Preview changes","Сравнить с сохранённым файлом"))
    wait(lambda:"-{" in raw(diff) and "+{" in raw(diff) and "Preview-only fixture" in raw(diff))
    assert flake.read_text()==old
    # Exercise realized text/expander/stack controls through multiple route
    # switches, including leaving an exact reviewed preview. Hidden editors
    # must not enter the accessible tree of an unrelated page.
    for route in ("installed", "dock", "home"):
        open_page(route)
        wait(lambda:not ui.has(source) and not ui.has(diff))
        open_page("nixos")
        wait(lambda:raw(source)==new and ui.find(apply,ACT))
        assert "Preview-only fixture" in raw(diff) and flake.read_text()==old
        diagnostics=(root/"settings.log").read_text(errors="replace")
        assert "Gtk-CRITICAL" not in diagnostics and "Gdk-CRITICAL" not in diagnostics, diagnostics
    # Change only the isolated Mosaic TOML; the cached editor must keep its
    # source buffer, revision-bound review and accessible control identities.
    cfg=Path(env["XDG_CONFIG_HOME"])/"mosaic-shell"/"config.toml"
    cfg.parent.mkdir(exist_ok=True)
    source_id=ui.target(source,EDIT,{})
    apply_id=ui.target(apply,ACT,{})
    prior=env["MOSAIC_SETTINGS_LANGUAGE"]
    for rev,locale in enumerate(("en" if prior=="ru" else "ru",prior),1):
        replacement=cfg.with_suffix(".new")
        replacement.write_text(f'schema_version=2\nrevision={rev}\npins=[]\n[general]\nlanguage="{locale}"\n')
        replacement.replace(cfg)
        translated_source=source[locale=="ru"]
        translated_diff=diff[locale=="ru"]
        translated_apply=apply[locale=="ru"]
        wait(lambda:ui.has(translated_source) and ui.has(translated_apply))
        assert ui.target(translated_source,EDIT,{})==source_id
        assert ui.target(translated_apply,ACT,{})==apply_id
        assert raw(translated_source)==new
        wait(lambda:("Текущее поколение" if locale=="ru" else "Running generation") in raw(translated_diff))
        assert "Preview-only fixture" in raw(translated_diff) and flake.read_text()==old
    print("PASS: live language relabel retains reviewed draft, diff and control identity",flush=True)
    ui.press(apply);ui.press(("Cancel","Отмена"))
    assert flake.read_text()==old and raw(source)==new
    edit(source,new.replace("only","second")); assert not ui.find(apply,ACT)
    print("PASS: fixed preview action, route-retained draft, actual diff, modal cancellation and stale-token invalidation; no system activation",flush=True)
