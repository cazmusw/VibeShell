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
pub(super) fn initial() -> String {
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
        let groups = [
            ("Службы и приложения", "Services and apps"),
            ("Загрузка и временные файлы", "Boot and temporary files"),
            ("Память и zram", "Memory and zram"),
            ("Сборка и очистка Nix", "Nix builds and cleanup"),
            ("Язык и часовой пояс", "Language and time zone"),
        ]
        .map(|(ru, en)| {
            let expander = gtk::Expander::new(None);
            locale.bind(&expander, ru, en, |w, s| w.set_label(Some(s)));
            let panel = gtk::Box::new(gtk::Orientation::Vertical, 8);
            panel.set_margin_top(8);
            panel.set_margin_bottom(8);
            expander.set_child(Some(&panel));
            body.append(&expander);
            panel
        });
        for option in OPTIONS.iter() {
            let (ru, en) = (option.ru, option.en);
            let row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
            let name = locale.text(ru, en, "");
            name.set_hexpand(true);
            row.append(&name);
            let mut labels = vec![tr("Из модуля", "Inherit").to_owned()];
            labels.extend(option.values.iter().map(|value| match value {
                Value::Bool(true) => tr("Вкл.", "On").to_owned(),
                Value::Bool(false) => tr("Выкл.", "Off").to_owned(),
                Value::String(s) => s.clone(),
                v => v.to_string(),
            }));
            let choice =
                gtk::DropDown::from_strings(&labels.iter().map(String::as_str).collect::<Vec<_>>());
            choice.set_enable_search(labels.len() > 8);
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
                    for (option, choice) in &s.profile.rows {
                        let index = opts
                            .get(option.key)
                            .and_then(|v| option.values.iter().position(|x| x == v))
                            .map_or(0, |i| i + 1);
                        choice.set_selected(index as u32);
                    }
                    s.profile.updating.set(false);
                    s.profile.revision.replace(Some(rev.into()));
                    Ok(())
                });
            s.profile.status.set_text(&r.err().unwrap_or_else(|| {
                tr(
                    "«Из модуля» сохраняет значение из исходной конфигурации.",
                    "Inherit keeps the existing module value.",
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
        for (option, w) in &self.profile.rows {
            if let Some(i) = w.selected().checked_sub(1)
                && let Some(v) = option.values.get(i as usize)
            {
                system[option.key] = v.clone();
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
                let (view,scroll)=super::area(false,300);
                view.buffer().set_text(diff);
                scroll.set_vexpand(true);
                content.append(&scroll);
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
                Ok(true) => {
                    s.profile.clear();
                    s.profile.status.set_text(tr(
                        "Конфигурация записана и установлена.",
                        "Configuration saved and installed.",
                    ));
                }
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
