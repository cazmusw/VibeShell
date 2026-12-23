use crate::device_settings::{device_format, t};
mod operations;

use crate::network::{WifiProfile, WifiProfiles};
use gtk::{gio, prelude::*};
use std::{
    cell::{Cell, RefCell},
    ffi::OsStr,
    rc::Rc,
};

pub struct ProfilePane {
    pub widget: gtk::Box,
    pub back: gtk::Button,
    list: gtk::ListBox,
    status: gtk::Label,
    refresh: gtk::Button,
    busy: Cell<bool>,
    confirmation: gtk::Box,
    prompt: gtk::Label,
    offer: RefCell<Option<(String, WifiProfile)>>,
}

impl ProfilePane {
    pub fn new() -> Rc<Self> {
        let widget = gtk::Box::new(gtk::Orientation::Vertical, 10);
        let actions = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        let back = gtk::Button::with_label(t("К сетям", "Back to networks"));
        let editor = gtk::Button::with_label(t("Внешний редактор", "External editor"));
        let refresh = gtk::Button::with_label(t("Обновить", "Refresh"));
        actions.append(&back);
        actions.append(&editor);
        actions.append(&refresh);
        widget.append(&actions);
        let status = gtk::Label::new(None);
        status.set_xalign(0.);
        status.set_wrap(true);
        widget.append(&status);
        let confirmation = gtk::Box::new(gtk::Orientation::Vertical, 8);
        confirmation.add_css_class("mosaic-card");
        confirmation.set_visible(false);
        let prompt = gtk::Label::new(None);
        prompt.set_xalign(0.);
        prompt.set_wrap(true);
        confirmation.append(&prompt);
        let choices = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        let cancel = gtk::Button::with_label(t("Отмена", "Cancel"));
        let delete = gtk::Button::with_label(t("Удалить профиль", "Delete profile"));
        delete.add_css_class("destructive-action");
        choices.append(&cancel);
        choices.append(&delete);
        confirmation.append(&choices);
        widget.append(&confirmation);
        let list = gtk::ListBox::new();
        list.set_selection_mode(gtk::SelectionMode::None);
        widget.append(
            &gtk::ScrolledWindow::builder()
                .vexpand(true)
                .min_content_height(120)
                .max_content_height(420)
                .propagate_natural_height(true)
                .hscrollbar_policy(gtk::PolicyType::Never)
                .child(&list)
                .build(),
        );

        let pane = Rc::new(Self {
            widget,
            back,
            list,
            status,
            refresh,
            busy: Cell::new(false),
            confirmation,
            prompt,
            offer: RefCell::new(None),
        });
        let weak = Rc::downgrade(&pane);
        pane.refresh.connect_clicked(move |_| {
            if let Some(pane) = weak.upgrade() {
                pane.load(None);
            }
        });
        let weak = Rc::downgrade(&pane);
        editor.connect_clicked(move |_| {
            if let Some(pane) = weak.upgrade() {
                pane.launch_editor(None);
            }
        });
        let weak = Rc::downgrade(&pane);
        cancel.connect_clicked(move |_| {
            if let Some(pane) = weak.upgrade() {
                pane.offer.borrow_mut().take();
                pane.update_controls();
            }
        });
        let weak = Rc::downgrade(&pane);
        delete.connect_clicked(move |_| {
            if let Some(pane) = weak.upgrade() {
                pane.delete();
            }
        });
        pane
    }

    fn render(self: &Rc<Self>, profiles: WifiProfiles, notice: Option<&str>) {
        self.status.set_text(if profiles.truncated {
            t(
                "Показаны первые 128 профилей Wi-Fi. Полный список доступен во внешнем редакторе",
                "Showing the first 128 Wi-Fi profiles. Open the external editor to see them all.",
            )
        } else if let Some(notice) = notice {
            notice
        } else if profiles.profiles.is_empty() {
            t("Сохранённых профилей Wi-Fi нет", "No saved Wi-Fi profiles")
        } else {
            t("Сохранённые профили Wi-Fi", "Saved Wi-Fi profiles")
        });
        for profile in profiles.profiles {
            let row = gtk::Box::new(gtk::Orientation::Horizontal, 10);
            row.set_margin_top(6);
            row.set_margin_bottom(6);
            row.set_tooltip_text(Some(&profile.uuid));
            let summary = gtk::Box::new(gtk::Orientation::Vertical, 3);
            for text in [&profile.name, &profile.ssid] {
                if !text.is_empty() {
                    let label = gtk::Label::new(Some(text));
                    label.set_xalign(0.);
                    label.set_ellipsize(gtk::pango::EllipsizeMode::End);
                    summary.append(&label);
                }
            }
            summary.set_hexpand(true);
            row.append(&summary);
            let edit = gtk::Button::with_label(t("Изменить…", "Edit…"));
            edit.update_property(&[gtk::accessible::Property::Label(&device_format!(
                "Изменить профиль {}",
                "Edit profile {}",
                profile.name
            ))]);
            edit.update_property(&[gtk::accessible::Property::Description(&profile.name)]);
            edit.set_valign(gtk::Align::Center);
            row.append(&edit);
            let weak = Rc::downgrade(self);
            let uuid = profile.uuid.clone();
            edit.connect_clicked(move |_| {
                if let Some(pane) = weak.upgrade() {
                    pane.launch_editor(Some(&uuid));
                }
            });
            let forget = gtk::Button::with_label(t("Удалить…", "Delete…"));
            forget.update_property(&[gtk::accessible::Property::Label(&device_format!(
                "Удалить профиль {}",
                "Delete profile {}",
                profile.name
            ))]);
            forget.update_property(&[gtk::accessible::Property::Description(&profile.name)]);
            forget.set_valign(gtk::Align::Center);
            row.append(&forget);
            self.list.append(&row);
            let weak = Rc::downgrade(self);
            let owner = profiles.owner.clone();
            forget.connect_clicked(move |_| {
                if let Some(pane) = weak.upgrade() {
                    pane.confirm(owner.clone(), profile.clone());
                }
            });
        }
    }

    fn set_busy(&self, busy: bool) {
        self.busy.set(busy);
        self.update_controls();
    }

    fn update_controls(&self) {
        let confirming = self.offer.borrow().is_some();
        self.confirmation.set_visible(confirming);
        self.refresh.set_sensitive(!self.busy.get());
        self.list.set_sensitive(!self.busy.get() && !confirming);
    }

    fn confirm(&self, owner: String, profile: WifiProfile) {
        let identification = if profile.ssid.is_empty() || profile.ssid == profile.name {
            device_format!(
                "Удалить профиль «{}»?",
                "Delete profile “{}”?",
                profile.name
            )
        } else {
            device_format!(
                "Удалить профиль «{}» для сети «{}»?",
                "Delete profile “{}” for network “{}”?",
                profile.name,
                profile.ssid
            )
        };
        self.prompt.set_text(&device_format!("{identification}\nЕсли профиль используется, подключение прервётся.\nUUID: {}", "{identification}\nIf this profile is in use, its connection will be disconnected.\nUUID: {}",
            profile.uuid
        ));
        *self.offer.borrow_mut() = Some((owner, profile));
        self.update_controls();
    }

    fn launch_editor(&self, uuid: Option<&str>) {
        let Some(editor) = gio_unix::DesktopAppInfo::new("nm-connection-editor.desktop") else {
            self.status.set_text(t(
                "Установите nm-connection-editor для расширенной настройки",
                "Install nm-connection-editor for advanced settings",
            ));
            return;
        };
        let result = if let Some(uuid) = uuid {
            let Some(executable) = editor.executable() else {
                self.status.set_text(t(
                    "Не найден исполняемый файл редактора",
                    "Editor executable not found",
                ));
                return;
            };
            gio::Subprocess::newv(
                &[
                    executable.as_os_str(),
                    OsStr::new("--edit"),
                    OsStr::new(uuid),
                ],
                gio::SubprocessFlags::NONE,
            )
            .map(|_| ())
        } else {
            let context = self.widget.display().app_launch_context();
            editor.launch(&[], Some(&context))
        };
        if result.is_err() {
            self.status.set_text(t(
                "Не удалось открыть редактор подключений",
                "Could not open the connection editor",
            ));
        }
    }
}
