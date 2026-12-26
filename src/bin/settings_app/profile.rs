//! Persistent preferences. The existing appearance pages still update the
//! running shell. Record only the acknowledged snapshot on explicit request.
use super::{Editor, editor_client, editor_locale::Translator, tr, widgets};
use crate::Center;
use gtk::{glib, prelude::*};
use serde_json::{Value, json};
use std::{
    cell::{Cell, RefCell},
    path::PathBuf,
    rc::{Rc, Weak},
};

const DEFAULT: &str = "/etc/nixos";
#[derive(serde::Deserialize)]
struct OptionRow {
    key: &'static str,
    ru: &'static str,
    en: &'static str,
    values: Vec<Value>,
}
static OPTIONS: std::sync::LazyLock<Vec<OptionRow>> = std::sync::LazyLock::new(|| {
    serde_json::from_str(include_str!("../../../assets/nixos-options.json"))
        .expect("packaged NixOS options")
});

fn location() -> PathBuf {
    glib::user_config_dir().join("mosaic-settings/nixos-directory")
}
pub(crate) fn initial() -> String {
    std::fs::read_to_string(location())
        .ok()
        .filter(|s| std::path::Path::new(s).is_absolute())
        .unwrap_or_else(|| DEFAULT.into())
}

pub(super) struct Profile {
    center: Weak<Center>,
    rows: Vec<(&'static OptionRow, gtk::DropDown)>,
    load: gtk::Button,
    reset: gtk::Button,
    save: gtk::Button,
    body: gtk::Box,
    status: gtk::Label,
    defaults: RefCell<Value>,
    versions: gtk::Label,
    packages: gtk::Label,
    revision: RefCell<Option<String>>,
    changed: Cell<bool>,
    updating: Cell<bool>,
}

fn snapshot(cfg: &toml::Value) -> Result<Value, String> {
    let settings: mosaic_core::settings::Settings =
        cfg.clone().try_into().map_err(|e| format!("{e}"))?;
    mosaic_core::settings::validate(&settings).map_err(|e| e.to_string())?;
    Ok(
        json!({"general":settings.general,"theme":settings.theme,"panel":settings.panel,
              "dock":settings.dock,"pins":settings.pins}),
    )
}

impl OptionRow {
    fn page(&self) -> &'static str {
        match self.key {
            "i18n.defaultLocale" => "language",
            "time.timeZone" => "datetime",
            "services.printing.enable" => "printers",
            "services.upower.enable" | "services.power-profiles-daemon.enable" => "power",
            "services.fstrim.enable"
            | "boot.tmp.cleanOnBoot"
            | "boot.tmp.useTmpfs"
            | "nix.gc.automatic"
            | "nix.gc.dates"
            | "nix.optimise.automatic" => "storage",
            k if k.starts_with("zramSwap.") || k.starts_with("services.earlyoom.") => "performance",
            k if k.starts_with("boot.loader.") => "startup",
            k if k.starts_with("programs.") || k.starts_with("virtualisation.") => "components",
            _ => "configuration",
        }
    }

    fn label(&self, v: &Value) -> String {
        match v {
            Value::Bool(true) => tr("Вкл.", "On").into(),
            Value::Bool(false) => tr("Выкл.", "Off").into(),
            Value::String(s) if self.key == "i18n.defaultLocale" => match s.as_str() {
                "ru_RU.UTF-8" => "Русский (Россия)",
                "en_US.UTF-8" => "English (US)",
                "en_GB.UTF-8" => "English (UK)",
                "nl_NL.UTF-8" => "Nederlands (Nederland)",
                "de_DE.UTF-8" => "Deutsch (Deutschland)",
                "fr_FR.UTF-8" => "Français (France)",
                "es_ES.UTF-8" => "Español (España)",
                "uk_UA.UTF-8" => "Українська (Україна)",
                _ => s,
            }
            .into(),
            Value::String(s) => s.clone(),
            _ => v.to_string(),
        }
    }

    fn alternatives<'a>(&'a self, default: &'a Value) -> impl Iterator<Item = &'a Value> {
        self.values.iter().filter(move |v| *v != default)
    }

    fn set_options(&self, choice: &gtk::DropDown, default: &Value, selected: &Value) {
        let first = if default.is_null() {
            tr("Не определено", "Unresolved").to_string()
        } else {
            format!("{} · {}", self.label(default), tr("исходное", "default"))
        };
        let mut labels = vec![first];
        labels.extend(self.alternatives(default).map(|v| self.label(v)));
        let index = self
            .alternatives(default)
            .position(|v| v == selected)
            .map_or(0, |i| i + 1);
        let strings = gtk::StringList::new(&labels.iter().map(String::as_str).collect::<Vec<_>>());
        choice.set_model(Some(&strings));
        choice.set_selected(index as u32);
    }

    fn languages(&self, master: &gtk::DropDown) -> gtk::Grid {
        let grid = gtk::Grid::builder()
            .column_spacing(16)
            .row_spacing(6)
            .build();
        let mut group = None;
        for index in 0..=self.values.len() {
            let button = gtk::ToggleButton::new();
            button.set_group(group.as_ref());
            group.get_or_insert_with(|| button.clone());
            master
                .bind_property("model", &button, "label")
                .transform_to(move |_, model: gtk::gio::ListModel| {
                    let list = model.downcast::<gtk::StringList>().ok()?;
                    Some(list.string(index as u32).unwrap_or_default().to_string())
                })
                .sync_create()
                .build();
            button
                .bind_property("label", &button, "visible")
                .transform_to(|_, s: String| Some(!s.is_empty()))
                .sync_create()
                .build();
            button.update_property(&[gtk::accessible::Property::Label(
                button.label().as_deref().unwrap_or(""),
            )]);
            button.connect_label_notify(|b| {
                b.update_property(&[gtk::accessible::Property::Label(
                    b.label().as_deref().unwrap_or(""),
                )])
            });
            master
                .bind_property("selected", &button, "active")
                .transform_to(move |_, selected: u32| Some(selected == index as u32))
                .sync_create()
                .build();
            let master = master.clone();
            button.connect_toggled(move |b| {
                if b.is_active() {
                    master.set_selected(index as u32)
                }
            });
            grid.attach(&button, (index % 2) as i32, (index / 2) as i32, 1, 1);
        }
        grid
    }

    fn dropdown(&self) -> gtk::DropDown {
        let choice = gtk::DropDown::from_strings(&["…"]);
        choice.set_enable_search(self.values.len() > 10);
        choice
    }
}

// Each route is rebuilt on navigation. Keep the draft in the window's
// persistent profile and bind only the visible page's controls to it.
impl Center {
    pub(crate) fn preferences_on_page(self: &Rc<Self>, page: &str) {
        let system = OPTIONS.iter().any(|o| o.page() == page);
        if !system
            && page != "versions"
            && !crate::fields::FIELDS.iter().any(|f| f.page == page)
            && !matches!(page, "fonts" | "pointer" | "reading" | "activity")
        {
            return;
        }
        self.nixos_panel.borrow_mut().get_or_insert_with(|| {
            let panel = super::panel(self);
            panel.set_visible(false);
            self.items.for_route("nixos").append(&panel);
            panel
        });
        let Some(editor) = self.nixos_editor.borrow().upgrade() else {
            return;
        };
        let profile = &editor.profile;
        if profile.revision.borrow().is_none()
            && profile.load.is_sensitive()
            && editor.root.text().as_str() == initial()
        {
            editor.load_profile();
        }
        if page == "versions" {
            let card = widgets::card(
                tr("Версии в конфигурации", "Configured revisions"),
                &editor.root.text(),
            );
            for source in [&profile.versions, &profile.status] {
                let label = widgets::text("", "");
                label.set_selectable(true);
                source
                    .bind_property("label", &label, "label")
                    .sync_create()
                    .build();
                card.append(&label);
            }
            self.items.append(&card);
            return;
        }
        let card = widgets::card(
            tr("Постоянные настройки NixOS", "Persistent NixOS preferences"),
            tr(
                "«Записать» сохранит текущий вид и установит все выбранные параметры системы.",
                "Record saves the current appearance and installs all selected system preferences.",
            ),
        );
        let body = gtk::Box::new(gtk::Orientation::Vertical, 8);
        for (option, master) in profile.rows.iter().filter(|(o, _)| o.page() == page) {
            let row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
            let name = tr(option.ru, option.en);
            if option.key == "i18n.defaultLocale" {
                body.append(&widgets::text(name, "heading"));
                let languages = option.languages(master);
                languages.set_widget_name(option.key);
                body.append(&languages);
                continue;
            }
            let title = widgets::text(name, "");
            title.set_hexpand(true);
            row.append(&title);
            let choice = option.dropdown();
            choice.set_widget_name(option.key);
            master
                .bind_property("model", &choice, "model")
                .sync_create()
                .build();
            choice.update_property(&[gtk::accessible::Property::Label(name)]);
            master
                .bind_property("selected", &choice, "selected")
                .bidirectional()
                .sync_create()
                .build();
            row.append(&choice);
            body.append(&row);
        }
        let save = widgets::button(tr("Записать", "Record"));
        save.add_css_class("suggested-action");
        let weak = Rc::downgrade(&editor);
        save.connect_clicked(move |_| {
            if let Some(editor) = weak.upgrade() {
                editor.record()
            }
        });
        body.append(&save);
        for property in ["visible", "sensitive"] {
            profile
                .body
                .bind_property(property, &body, property)
                .sync_create()
                .build();
        }
        card.append(&body);
        let status = widgets::text("", "mosaic-muted");
        profile
            .status
            .bind_property("label", &status, "label")
            .sync_create()
            .build();
        card.append(&status);
        self.items.append(&card);
        self.link(
            "nixos",
            tr("Папка конфигурации NixOS", "NixOS configuration folder"),
            &editor.root.text(),
            None,
        );
    }
}

impl Profile {
    pub(super) fn new(center: &Rc<Center>, parent: &gtk::Box, locale: &mut Translator) -> Self {
        let card = gtk::Box::new(gtk::Orientation::Vertical, 8);
        card.add_css_class("settings-card");
        card.append(&locale.text("Постоянные настройки", "Persistent preferences", "heading"));
        card.append(&locale.text("Внешний вид меняется сразу. «Записать» сохранит текущие настройки оболочки и выбранные параметры системы, затем установит поколение NixOS. Wi-Fi и Bluetooth останутся на этом компьютере.",
            "Appearance changes immediately. Record saves current shell preferences and selected system options, then installs a NixOS generation. Wi-Fi and Bluetooth stay local.","mosaic-muted"));
        let actions = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        let reset = locale.button("Вернуть /etc/nixos", "Use /etc/nixos");
        let load = locale.button("Загрузить настройки", "Load preferences");
        actions.append(&load);
        actions.append(&reset);
        card.append(&actions);
        let body = gtk::Box::new(gtk::Orientation::Vertical, 6);
        let mut rows = Vec::new();
        let tabs = gtk::Stack::builder().vhomogeneous(false).build();
        let switcher = gtk::StackSwitcher::builder()
            .stack(&tabs)
            .halign(gtk::Align::Start)
            .build();
        let scroll = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Automatic)
            .vscrollbar_policy(gtk::PolicyType::Never)
            .child(&switcher)
            .build();
        body.append(&scroll);
        body.append(&tabs);
        let groups = [
            ("Службы", "Services"),
            ("Загрузка", "Boot"),
            ("Память", "Memory"),
            ("Nix", "Nix"),
            ("Язык и время", "Language & time"),
            ("Версии", "Versions"),
            ("Пакеты", "Packages"),
        ]
        .map(|(ru, en)| {
            let panel = gtk::Box::new(gtk::Orientation::Vertical, 8);
            panel.set_margin_top(8);
            panel.set_margin_bottom(8);
            let page = tabs.add_titled(&panel, Some(en), en);
            locale.bind(&page, ru, en, |p, s| p.set_title(s));
            panel
        });
        let versions = widgets::text("", "");
        versions.set_selectable(true);
        groups[5].append(&versions);
        let apps = locale.button(
            "Приложения и версии пакетов",
            "Applications and package versions",
        );
        let weak = Rc::downgrade(center);
        apps.connect_clicked(move |_| {
            if let Some(c) = weak.upgrade() {
                c.go("installed", true, None)
            }
        });
        let packages = widgets::text("", "");
        packages.set_selectable(true);
        groups[6].append(&apps);
        groups[6].append(&locale.text("Канал и закреплённая версия в конфигурации. Откройте каталог для сравнения с активным поколением.","Configured channel and version pins. Open the catalog to compare with the active generation.","mosaic-muted"));
        groups[6].append(&packages);
        for option in OPTIONS.iter() {
            let (ru, en) = (option.ru, option.en);
            let row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
            let name = locale.text(ru, en, "");
            name.set_hexpand(true);
            row.append(&name);
            let choice = option.dropdown();
            locale.accessible(&choice, ru, en);
            row.append(&choice);
            let group = match option.key.split('.').next() {
                Some("boot") => 1,
                Some("zramSwap") => 2,
                Some("nix") => 3,
                Some("i18n" | "time") => 4,
                _ if option.key.starts_with("services.earlyoom.") => 2,
                _ => 0,
            };
            groups[group].append(&row);
            rows.push((option, choice));
        }
        let save = locale.button("Записать", "Record");
        save.add_css_class("suggested-action");
        body.append(&save);
        card.append(&body);
        let status = widgets::text("", "mosaic-muted");
        card.append(&status);
        parent.append(&card);
        Self {
            center: Rc::downgrade(center),
            rows,
            load,
            reset,
            save,
            body,
            status,
            versions,
            packages,
            defaults: Default::default(),
            revision: Default::default(),
            changed: Cell::new(false),
            updating: Cell::new(false),
        }
    }
    pub(super) fn dirty(&self) -> bool {
        self.changed.get()
    }
    pub(super) fn clear(&self) {
        self.revision.take();
        self.versions.set_text("");
        self.packages.set_text("");
        self.changed.set(false);
        self.body.set_visible(false);
        self.status.set_text("");
    }
    pub(super) fn sync(&self, idle: bool) {
        self.load.set_sensitive(idle);
        self.reset.set_sensitive(idle && !self.dirty());
        self.body.set_visible(self.revision.borrow().is_some());
        self.body.set_sensitive(idle);
    }
    fn live(&self) -> Result<Value, String> {
        let center = self.center.upgrade().ok_or("Settings window closed")?;
        if center.busy.get() || !center.queued.borrow().is_empty() {
            return Err(tr(
                "Дождитесь сохранения внешнего вида.",
                "Wait for appearance changes to finish.",
            )
            .into());
        }
        let cfg = center.cfg.borrow();
        let mut captured = snapshot(
            &cfg.as_ref()
                .ok_or(tr("Нет связи с оболочкой", "Shell disconnected"))?
                .cfg,
        )?;
        captured["desktop"] = mosaic_shell_tools::settings::desktop_profile::snapshot();
        Ok(captured)
    }
}

impl Editor {
    pub(super) fn wire_profile(self: &Rc<Self>) {
        let weak = Rc::downgrade(self);
        self.root.connect_changed(move |_| {
            if let Some(s) = weak.upgrade() {
                s.profile.clear();
            }
        });
        let weak = Rc::downgrade(self);
        self.profile.reset.connect_clicked(move |_| {
            if let Some(s) = weak.upgrade() {
                s.root.set_text(DEFAULT);
                s.load_profile();
            }
        });
        let weak = Rc::downgrade(self);
        self.profile.load.connect_clicked(move |_| {
            if let Some(s) = weak.upgrade() {
                s.load_profile()
            }
        });
        for (_, choice) in &self.profile.rows {
            let weak = Rc::downgrade(self);
            choice.connect_selected_notify(move |_| {
                if let Some(s) = weak.upgrade()
                    && !s.profile.updating.get()
                {
                    s.profile.changed.set(true);
                    s.sync();
                    s.profile
                        .status
                        .set_text(tr("Изменения ожидают записи.", "Changes pending."));
                }
            });
        }
        let weak = Rc::downgrade(self);
        self.profile.save.connect_clicked(move |_| {
            if let Some(s) = weak.upgrade() {
                s.record()
            }
        });
    }
    fn load_profile(self: &Rc<Self>) {
        self.refresh_profile(false);
    }
    fn refresh_profile(self: &Rc<Self>, installed: bool) {
        if self.busy.replace(true) {
            return;
        }
        let root = self.root.text().to_string();
        self.profile.clear();
        self.sync();
        let s = self.clone();
        glib::spawn_future_local(async move {
            let r = editor_client::request(json!({"op":"profile-read","root":root}), |_| {})
                .await
                .and_then(|v| {
                    let rev = v["revision"].as_str().ok_or("Missing revision")?;
                    let opts = v["system"].as_object().ok_or("Missing system options")?;
                    let path = location();
                    std::fs::create_dir_all(path.parent().unwrap()).map_err(|e| e.to_string())?;
                    glib::file_set_contents(&path, root.as_bytes()).map_err(|e| e.to_string())?;
                    s.profile.updating.set(true);
                    let defaults = &v["defaults"];
                    for (option, choice) in &s.profile.rows {
                        option.set_options(
                            choice,
                            &defaults[option.key],
                            opts.get(option.key).unwrap_or(&Value::Null),
                        );
                    }
                    s.profile.defaults.replace(defaults.clone());
                    let packages = v["packages"]
                        .as_object()
                        .into_iter()
                        .flatten()
                        .filter_map(|(name, val)| {
                            let source = val.as_str()?;
                            Some(match v["versions"][name].as_str() {
                                Some(pin) => format!("{name}  ·  {source}  ·  {pin}"),
                                None => format!("{name}  ·  {source}"),
                            })
                        })
                        .collect::<Vec<_>>();
                    s.profile.packages.set_text(&packages.join("\n"));
                    let pins = v["versions"]
                        .as_object()
                        .into_iter()
                        .flatten()
                        .filter_map(|(name, val)| Some(format!("{name}  ·  {}", val.as_str()?)))
                        .collect::<Vec<_>>();
                    s.profile.versions.set_text(
                        if pins.is_empty() {
                            tr("Нет закреплённых ревизий", "No locked revisions").into()
                        } else {
                            pins.join("\n")
                        }
                        .as_str(),
                    );
                    s.profile.updating.set(false);
                    s.profile.revision.replace(Some(rev.into()));
                    Ok(())
                });
            s.profile.status.set_text(&r.err().unwrap_or_else(|| {
                if installed {
                    return tr(
                        "Конфигурация записана и установлена.",
                        "Configuration saved and installed.",
                    )
                    .into();
                }
                tr(
                    "Выбор исходного значения снимает переопределение.",
                    "Selecting the default removes the override.",
                )
                .into()
            }));
            s.busy.set(false);
            s.sync();
        });
    }
    fn record(self: &Rc<Self>) {
        let Some(revision) = self.profile.revision.borrow().clone() else {
            return;
        };
        let shell = match self.profile.live() {
            Ok(v) => v,
            Err(e) => {
                self.profile.status.set_text(&e);
                return;
            }
        };
        let mut system = json!({});
        let mut summary = Vec::new();
        let defaults = self.profile.defaults.borrow();
        for (option, w) in &self.profile.rows {
            if let Some(i) = w.selected().checked_sub(1)
                && let Some(v) = option.alternatives(&defaults[option.key]).nth(i as usize)
            {
                system[option.key] = v.clone();
                summary.push(format!(
                    "{} — {}",
                    tr(option.ru, option.en),
                    option.label(v)
                ));
            }
        }
        let mut request = json!({"op":"profile-preview","root":self.root.text().as_str(),"revision":revision,"profile":{"shell":shell,"system":system}});
        if self.busy.replace(true) {
            return;
        }
        self.sync();
        let s = self.clone();
        glib::spawn_future_local(async move {
            let result = async {
                let plan=editor_client::request(request.clone(), |_|{}).await?;
                let token=plan["token"].as_str().ok_or("Missing preview token")?;
                let diff=plan["diff"].as_str().ok_or("Missing changes")?;
                let window=s.root.root().and_then(|r|r.downcast::<gtk::Window>().ok()).ok_or("No window")?;
                let dialog=gtk::Window::builder().destroy_with_parent(true).transient_for(&window).modal(true)
                    .title(tr("Установка NixOS","Install NixOS configuration")).default_width(740).default_height(530).build();
                let content=gtk::Box::new(gtk::Orientation::Vertical,12);
                for edge in ["margin-top","margin-bottom","margin-start","margin-end"] {content.set_property(edge,16i32)}
                dialog.set_child(Some(&content));
                let warning=if request["root"]==DEFAULT {
                    tr("Исходники системы станут доступны в Nix store. Локальный файл EasyEffects учитывается при сборке, его значения могут попасть в результат. Проверьте изменения перед установкой.",
                    "Sources become readable in the Nix store. Local EasyEffects values may appear in build outputs. Review changes before installing.")
                }else{tr("После проверки будет установлено поколение из выбранной папки. Исходники будут доступны в Nix store.","The selected folder will be built and activated. Sources become readable in the Nix store.")};
                content.append(&widgets::text(&format!("{}\n{warning}",s.root.text()),""));
                summary.insert(0,tr("Текущие настройки Mosaic и рабочего стола","Current Mosaic and desktop preferences").into());
                let overview=widgets::text(&summary.join("\n"),"");
                let list=gtk::ScrolledWindow::builder().child(&overview).vexpand(true).build();
                content.append(&list);
                let (view,scroll)=super::area(false,200);
                view.buffer().set_text(diff);
                scroll.set_vexpand(true);
                let details=gtk::Expander::new(Some(tr("Изменения в файле","File changes")));
                details.set_child(Some(&scroll));
                content.append(&details);
                let buttons=gtk::Box::new(gtk::Orientation::Horizontal,8);
                buttons.set_halign(gtk::Align::End);
                let cancel=widgets::button(tr("Отмена","Cancel"));
                let confirm=widgets::button(tr("Записать и установить","Record and install"));
                buttons.append(&cancel);
                buttons.append(&confirm);
                content.append(&buttons);
                let (send,recv)=async_channel::bounded(1);
                let yes=send.clone();
                confirm.connect_clicked(move |_|{let _=yes.try_send(true);});
                let no=send.clone();
                cancel.connect_clicked(move |_|{let _=no.try_send(false);});
                dialog.connect_close_request(move |_| {let _=send.try_send(false);glib::Propagation::Proceed});
                dialog.present();
                cancel.grab_focus();
                let accepted=recv.recv().await.unwrap_or(false);
                dialog.close();
                if !accepted {return Ok(false)}
                if s.profile.live()?!=request["profile"]["shell"] {return Err(tr("Внешний вид изменился. Повторите запись.","Appearance changed. Review again.").into())}
                request["op"]=json!("profile-write");
                request["token"]=json!(token);
                request["confirmed"]=json!(true);
                let result=editor_client::request(request,|stage|s.profile.status.set_text(editor_client::stage(stage,super::system::english()))).await?;
                if result["saved"]!=true{return Err("Installation not confirmed".to_string())}
                Ok(true)
            }.await;
            s.busy.set(false);
            match result {
                Ok(true) => s.refresh_profile(true),
                Ok(false) => s
                    .profile
                    .status
                    .set_text(tr("Установка отменена.", "Installation cancelled.")),
                Err(e) => s.profile.status.set_text(&e),
            }
            s.sync();
        });
    }
}

pub(crate) fn searchable_options()
-> impl Iterator<Item = (&'static str, &'static str, &'static str, &'static str)> {
    OPTIONS.iter().map(|o| (o.page(), o.key, o.ru, o.en))
}

#[cfg(test)]
mod tests {
    #[test]
    fn snapshot_contains_only_shell_preferences() {
        let cfg = toml::Value::try_from(mosaic_core::settings::Settings::default()).unwrap();
        let data = super::snapshot(&cfg).unwrap();
        assert_eq!(data.as_object().unwrap().len(), 5);
        for f in crate::fields::FIELDS {
            let v = crate::fields::value(&cfg, f.key).unwrap();
            let saved = f.key.split('.').try_fold(&data, |p, k| p.get(k));
            if let Some(s) = saved {
                assert_eq!(s, &serde_json::to_value(v).unwrap())
            } else {
                assert_eq!(v.as_str(), Some(""), "{}", f.key)
            }
        }
        for key in ["wifi", "bluetooth", "revision", "dock_icons"] {
            assert!(data.get(key).is_none())
        }
    }
}
