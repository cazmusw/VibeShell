//! Settings page (Win11 Task Manager style, applied immediately).

use crate::i18n::{Lang, tr};
use crate::model::{Accent, Page, Settings, ThemeMode, UpdateSpeed};
use crate::pages::Shared;
use gtk::prelude::*;
use std::cell::Cell;
use std::rc::Rc;

#[derive(Clone)]
pub struct SettingsPage {
    pub widget: gtk::Box,
    content: gtk::Box,
    state: Shared,
    on_change: Rc<dyn Fn(Settings)>,
    suppress: Rc<Cell<bool>>,
}

impl SettingsPage {
    pub fn new(state: Shared, on_change: impl Fn(Settings) + 'static) -> Self {
        let content = gtk::Box::new(gtk::Orientation::Vertical, 0);
        content.add_css_class("settings-content");
        content.set_halign(gtk::Align::Start);
        content.set_valign(gtk::Align::Start);
        content.set_size_request(620, -1);
        let scroll = gtk::ScrolledWindow::new();
        scroll.set_child(Some(&content));
        scroll.set_policy(gtk::PolicyType::Never, gtk::PolicyType::Automatic);
        scroll.set_vexpand(true);
        scroll.set_hexpand(true);
        let widget = gtk::Box::new(gtk::Orientation::Vertical, 0);
        widget.add_css_class("settings-page");
        widget.set_hexpand(true);
        widget.set_vexpand(true);
        widget.append(&scroll);
        let page = Self {
            widget,
            content,
            state,
            on_change: Rc::new(on_change),
            suppress: Rc::new(Cell::new(false)),
        };
        page.rebuild();
        page
    }

    fn emit(&self, mutate: impl FnOnce(&mut Settings)) {
        if self.suppress.get() {
            return;
        }
        let new = {
            let mut st = self.state.borrow_mut();
            mutate(&mut st.settings);
            st.settings.clone()
        };
        (self.on_change)(new);
    }

    pub fn rebuild(&self) {
        self.suppress.set(true);
        while let Some(c) = self.content.first_child() {
            self.content.remove(&c);
        }
        let settings = self.state.borrow().settings.clone();

        let title = gtk::Label::new(Some(tr("settings")));
        title.add_css_class("settings-title");
        title.set_xalign(0.0);
        title.set_margin_bottom(14);
        self.content.append(&title);

        // ---- General ----------------------------------------------------
        self.content.append(&self.section_heading(tr("general"), 0));
        let pages: Vec<String> = Page::ALL.iter().map(|p| p.label().to_string()).collect();
        let page_idx = Page::ALL.iter().position(|p| *p == settings.default_page).unwrap_or(0);
        self.combo_block(tr("default_page"), &pages, page_idx, {
            let page = self.clone();
            move |i| {
                let p = Page::ALL.get(i).copied().unwrap_or(Page::Processes);
                page.emit(move |s| s.default_page = p);
            }
        });
        let speeds = vec![
            tr("update_high").to_string(),
            tr("update_normal").to_string(),
            tr("update_low").to_string(),
            tr("update_paused").to_string(),
        ];
        let speed_idx = match settings.speed {
            UpdateSpeed::High => 0,
            UpdateSpeed::Normal => 1,
            UpdateSpeed::Low => 2,
            UpdateSpeed::Paused => 3,
        };
        self.combo_block(tr("update_speed"), &speeds, speed_idx, {
            let page = self.clone();
            move |i| {
                let sp = match i {
                    0 => UpdateSpeed::High,
                    1 => UpdateSpeed::Normal,
                    2 => UpdateSpeed::Low,
                    _ => UpdateSpeed::Paused,
                };
                page.emit(move |s| s.speed = sp);
            }
        });
        self.check_block(tr("show_gpu_column"), settings.show_gpu, {
            let page = self.clone();
            move |on| page.emit(move |s| s.show_gpu = on)
        });

        // ---- Appearance -------------------------------------------------
        self.content.append(&self.section_heading(tr("appearance"), 22));
        let themes = vec![
            tr("theme_system").to_string(),
            tr("theme_light").to_string(),
            tr("theme_dark").to_string(),
        ];
        let theme_idx = match settings.theme {
            ThemeMode::System => 0,
            ThemeMode::Light => 1,
            ThemeMode::Dark => 2,
        };
        self.combo_block(tr("theme"), &themes, theme_idx, {
            let page = self.clone();
            move |i| {
                let t = match i {
                    1 => ThemeMode::Light,
                    2 => ThemeMode::Dark,
                    _ => ThemeMode::System,
                };
                page.emit(move |s| s.theme = t);
            }
        });
        let accents = vec![
            tr("accent_blue").to_string(),
            tr("accent_purple").to_string(),
            tr("accent_teal").to_string(),
            tr("accent_orange").to_string(),
            tr("accent_pink").to_string(),
        ];
        let accent_idx = match settings.accent {
            Accent::Blue => 0,
            Accent::Purple => 1,
            Accent::Teal => 2,
            Accent::Orange => 3,
            Accent::Pink => 4,
        };
        self.combo_block(tr("accent_color"), &accents, accent_idx, {
            let page = self.clone();
            move |i| {
                let a = match i {
                    1 => Accent::Purple,
                    2 => Accent::Teal,
                    3 => Accent::Orange,
                    4 => Accent::Pink,
                    _ => Accent::Blue,
                };
                page.emit(move |s| s.accent = a);
            }
        });
        self.check_block(tr("transparency"), settings.transparency, {
            let page = self.clone();
            move |on| page.emit(move |s| s.transparency = on)
        });

        // ---- Language ---------------------------------------------------
        self.content.append(&self.section_heading(tr("language"), 22));
        let langs = vec![
            tr("system_language").to_string(),
            tr("russian").to_string(),
            tr("english").to_string(),
        ];
        let lang_idx = match settings.language {
            None => 0,
            Some(Lang::Ru) => 1,
            Some(Lang::En) => 2,
        };
        self.combo_block("", &langs, lang_idx, {
            let page = self.clone();
            move |i| {
                let l = match i {
                    0 => None,
                    1 => Some(Lang::Ru),
                    _ => Some(Lang::En),
                };
                page.emit(move |s| s.language = l);
            }
        });

        // ---- Reset ------------------------------------------------------
        let reset = gtk::Button::with_label(tr("reset_settings"));
        reset.add_css_class("settings-reset");
        reset.set_halign(gtk::Align::Start);
        reset.set_margin_top(28);
        {
            let page = self.clone();
            reset.connect_clicked(move |_| {
                page.emit(|s| *s = Settings::default());
            });
        }
        self.content.append(&reset);

        self.suppress.set(false);
    }

    fn section_heading(&self, text: &str, top: i32) -> gtk::Label {
        let l = gtk::Label::new(Some(text));
        l.add_css_class("settings-section");
        l.set_xalign(0.0);
        l.set_margin_top(top);
        l.set_margin_bottom(2);
        l
    }

    fn combo_block(
        &self,
        label: &str,
        options: &[String],
        selected: usize,
        on_select: impl Fn(usize) + 'static,
    ) {
        if !label.is_empty() {
            let l = gtk::Label::new(Some(label));
            l.add_css_class("settings-heading");
            l.set_xalign(0.0);
            l.set_margin_top(12);
            l.set_margin_bottom(6);
            self.content.append(&l);
        } else {
            let spacer = gtk::Box::new(gtk::Orientation::Vertical, 0);
            spacer.set_size_request(-1, 12);
            self.content.append(&spacer);
        }
        let refs: Vec<&str> = options.iter().map(|s| s.as_str()).collect();
        let dropdown = gtk::DropDown::from_strings(&refs);
        dropdown.set_selected(selected.min(options.len().saturating_sub(1)) as u32);
        dropdown.set_halign(gtk::Align::Start);
        dropdown.set_size_request(150, -1);
        let suppress = self.suppress.clone();
        dropdown.connect_selected_notify(move |d| {
            if !suppress.get() {
                on_select(d.selected() as usize);
            }
        });
        self.content.append(&dropdown);
    }

    fn check_block(&self, label: &str, active: bool, on_toggle: impl Fn(bool) + 'static) {
        let cb = gtk::CheckButton::with_label(label);
        cb.set_active(active);
        cb.set_halign(gtk::Align::Start);
        cb.set_margin_top(8);
        let suppress = self.suppress.clone();
        cb.connect_toggled(move |c| {
            if !suppress.get() {
                on_toggle(c.is_active());
            }
        });
        self.content.append(&cb);
    }
}
