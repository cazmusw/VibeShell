//! Fluent menus and modal dialogs.

use crate::i18n::tr;
use crate::model::{ColumnId, ColumnSpec};
use gtk::prelude::*;
use std::rc::Rc;

#[derive(Clone)]
pub enum MenuEntry {
    Action {
        label: String,
        id: String,
        enabled: bool,
    },
    Separator,
    Submenu {
        label: String,
        items: Vec<MenuEntry>,
    },
}

impl MenuEntry {
    pub fn item(label: impl Into<String>, id: impl Into<String>) -> Self {
        Self::Action {
            label: label.into(),
            id: id.into(),
            enabled: true,
        }
    }
    pub fn tr(label: &'static str, id: impl Into<String>) -> Self {
        Self::Action {
            label: tr(label).to_string(),
            id: id.into(),
            enabled: true,
        }
    }
    pub fn item_enabled(label: impl Into<String>, id: impl Into<String>, enabled: bool) -> Self {
        Self::Action {
            label: label.into(),
            id: id.into(),
            enabled,
        }
    }
    pub fn sep() -> Self {
        Self::Separator
    }
    pub fn sub(label: impl Into<String>, items: Vec<MenuEntry>) -> Self {
        Self::Submenu {
            label: label.into(),
            items,
        }
    }
    pub fn sub_tr(label: &'static str, items: Vec<MenuEntry>) -> Self {
        Self::Submenu {
            label: tr(label).to_string(),
            items,
        }
    }
}

pub fn show_menu(
    parent: &impl IsA<gtk::Widget>,
    x: f64,
    y: f64,
    entries: Vec<MenuEntry>,
    on_action: impl Fn(&str) + 'static,
) {
    let pop = gtk::Popover::new();
    pop.add_css_class("win-menu-pop");
    pop.set_has_arrow(false);
    let on_action: Rc<dyn Fn(&str)> = Rc::new(on_action);
    let content = gtk::Box::new(gtk::Orientation::Vertical, 0);
    content.add_css_class("win-menu");
    content.set_size_request(180, -1);
    let subs: Rc<std::cell::RefCell<Vec<gtk::Popover>>> =
        Rc::new(std::cell::RefCell::new(Vec::new()));
    for e in &entries {
        append_menu_entry(&content, e, &on_action, &pop, false, &subs);
    }
    pop.set_child(Some(&content));
    // Popovers anchored to a ScrolledWindow (or a Window) misbehave when
    // their content resizes (e.g. expanding an inline submenu): GTK closes
    // them right away. Anchor to the inner content widget instead, keeping
    // the same coordinate space.
    let given: gtk::Widget = parent.as_ref().clone().upcast();
    let anchor: gtk::Widget = if let Some(sw) = given.downcast_ref::<gtk::ScrolledWindow>() {
        sw.child().unwrap_or_else(|| given.clone())
    } else if let Some(win) = given.downcast_ref::<gtk::Window>() {
        win.child().unwrap_or_else(|| given.clone())
    } else {
        given.clone()
    };
    pop.set_parent(&anchor);
    pop.set_pointing_to(Some(&gtk::gdk::Rectangle::new(x as i32, y as i32, 1, 1)));
    pop.popup();
    let pop_weak = pop.downgrade();
    pop.connect_closed(move |_| {
        let open: Vec<gtk::Popover> = subs.borrow_mut().drain(..).collect();
        for sp in open {
            sp.popdown();
            sp.unparent();
        }
        if let Some(p) = pop_weak.upgrade() {
            p.unparent();
        }
    });
}

fn append_menu_entry(
    menu: &gtk::Box,
    e: &MenuEntry,
    on_action: &Rc<dyn Fn(&str)>,
    pop: &gtk::Popover,
    in_sub: bool,
    subs: &Rc<std::cell::RefCell<Vec<gtk::Popover>>>,
) {
    match e {
        MenuEntry::Separator => {
            let sep = gtk::Box::new(gtk::Orientation::Horizontal, 0);
            sep.add_css_class("win-menu-sep");
            sep.set_size_request(-1, 1);
            menu.append(&sep);
        }
        MenuEntry::Action { label, id, enabled } => {
            let btn = gtk::Button::new();
            btn.add_css_class("win-menu-item");
            if in_sub {
                btn.add_css_class("win-menu-subitem");
            }
            btn.set_sensitive(*enabled);
            let row = gtk::Box::new(gtk::Orientation::Horizontal, 0);
            let l = gtk::Label::new(Some(label));
            l.set_xalign(0.0);
            l.set_hexpand(true);
            row.append(&l);
            btn.set_child(Some(&row));
            let pop_c = pop.downgrade();
            let id_c = id.clone();
            let cb = on_action.clone();
            btn.connect_clicked(move |_| {
                if let Some(p) = pop_c.upgrade() {
                    p.popdown();
                }
                cb(&id_c);
            });
            menu.append(&btn);
        }
        MenuEntry::Submenu { label, items } => {
            let row_btn = gtk::Button::new();
            row_btn.add_css_class("win-menu-item");
            let row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
            let l = gtk::Label::new(Some(label));
            l.set_xalign(0.0);
            l.set_hexpand(true);
            row.append(&l);
            let chev = crate::widgets::glyph::glyph("chevron_right", 10);
            row.append(&chev);
            row_btn.set_child(Some(&row));
            let sub = gtk::Box::new(gtk::Orientation::Vertical, 0);
            sub.add_css_class("win-submenu");
            sub.set_visible(false);
            for item in items {
                append_menu_entry(&sub, item, on_action, pop, true, subs);
            }
            let sub_c = sub.clone();
            row_btn.connect_clicked(move |_| {
                sub_c.set_visible(!sub_c.is_visible());
            });
            menu.append(&row_btn);
            menu.append(&sub);
        }
    }
}

struct WinDialog {
    window: gtk::Window,
    body: gtk::Box,
    actions: gtk::Box,
}

impl WinDialog {
    fn new(title: &str, parent: &gtk::Window, width: i32, height: i32) -> Self {
        let window = gtk::Window::builder()
            .transient_for(parent)
            .modal(true)
            .default_width(width)
            .default_height(height)
            .resizable(false)
            .hide_on_close(true)
            .build();
        window.add_css_class("win-dialog");
        let bar = gtk::HeaderBar::new();
        bar.set_show_title_buttons(true);
        bar.set_decoration_layout(Some(":close"));
        let t = gtk::Label::new(Some(title));
        t.add_css_class("dialog-title");
        t.set_xalign(0.0);
        t.set_hexpand(true);
        bar.set_title_widget(Some(&gtk::Box::new(gtk::Orientation::Horizontal, 0)));
        bar.pack_start(&t);
        window.set_titlebar(Some(&bar));

        let body = gtk::Box::new(gtk::Orientation::Vertical, 12);
        body.add_css_class("dialog-body");
        body.set_vexpand(true);
        body.set_hexpand(true);
        let actions = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        actions.add_css_class("dialog-actions");
        actions.set_halign(gtk::Align::Fill);
        actions.set_homogeneous(false);
        let root = gtk::Box::new(gtk::Orientation::Vertical, 0);
        root.append(&body);
        root.append(&actions);
        window.set_child(Some(&root));
        Self {
            window,
            body,
            actions,
        }
    }

    fn button(&self, label: &str, suggested: bool, cb: impl Fn() + 'static) -> gtk::Button {
        let b = gtk::Button::with_label(label);
        b.add_css_class("dialog-action");
        if suggested {
            b.add_css_class("suggested");
        }
        if let Some(l) = b.child().and_downcast::<gtk::Label>() {
            l.set_xalign(0.5);
        }
        let win = self.window.clone();
        b.connect_clicked(move |_| {
            cb();
            win.close();
        });
        self.actions.append(&b);
        b
    }

    fn present(&self) {
        self.window.present();
    }
}

pub fn confirm_dialog(
    parent: &gtk::Window,
    title: &str,
    body: &str,
    on_confirm: impl Fn() + 'static,
) {
    confirm_dialog_action(parent, title, body, tr("end_task"), on_confirm);
}

pub fn confirm_dialog_action(
    parent: &gtk::Window,
    title: &str,
    body: &str,
    action_label: &str,
    on_confirm: impl Fn() + 'static,
) {
    let d = WinDialog::new(title, parent, 420, 190);
    let label = gtk::Label::new(Some(body));
    label.set_wrap(true);
    label.set_xalign(0.0);
    label.set_hexpand(true);
    label.set_vexpand(true);
    label.set_valign(gtk::Align::Start);
    d.body.append(&label);
    d.button(tr("cancel"), false, || {});
    d.button(action_label, true, on_confirm);
    d.present();
}

pub fn error_dialog(parent: &gtk::Window, message: &str) {
    let d = WinDialog::new(tr("error"), parent, 420, 160);
    let label = gtk::Label::new(Some(message));
    label.set_wrap(true);
    label.set_xalign(0.0);
    label.set_hexpand(true);
    label.set_vexpand(true);
    d.body.append(&label);
    d.button(tr("ok"), true, || {});
    d.present();
}

pub fn run_task_dialog(
    parent: &gtk::Window,
    elevated: bool,
    on_run: impl Fn(String, bool) + 'static,
) {
    let d = WinDialog::new(tr("run_new_task"), parent, 480, 210);
    let prompt = gtk::Label::new(Some(tr("open")));
    prompt.set_xalign(0.0);
    let entry = gtk::Entry::new();
    entry.set_hexpand(true);
    entry.set_activates_default(true);
    entry.add_css_class("search-entry");
    let row = gtk::Box::new(gtk::Orientation::Horizontal, 10);
    row.append(&prompt);
    row.append(&entry);
    d.body.append(&row);
    d.body
        .append(&gtk::Separator::new(gtk::Orientation::Horizontal));
    let admin = gtk::CheckButton::with_label(tr("run_with_admin"));
    admin.add_css_class("dlg-check");
    admin.set_active(elevated);
    d.body.append(&admin);
    let entry_cb = entry.clone();
    let admin_cb = admin.clone();
    d.button(tr("cancel"), false, || {});
    let ok = d.button(tr("ok"), true, move || {
        let cmd = entry_cb.text().to_string();
        if !cmd.trim().is_empty() {
            on_run(cmd.trim().to_string(), admin_cb.is_active());
        }
    });
    d.window.set_default_widget(Some(&ok));
    d.present();
    entry.grab_focus();
}

pub fn properties_dialog(
    parent: &gtk::Window,
    title: &str,
    sections: Vec<(&'static str, Vec<(String, String)>)>,
) {
    let d = WinDialog::new(title, parent, 560, 470);
    let notebook = gtk::Notebook::new();
    notebook.set_vexpand(true);
    notebook.set_hexpand(true);
    for (tab, rows) in sections {
        let grid = gtk::Grid::new();
        grid.set_row_spacing(10);
        grid.set_column_spacing(18);
        grid.set_margin_top(14);
        grid.set_margin_bottom(10);
        grid.set_margin_start(10);
        grid.set_margin_end(10);
        for (i, (k, v)) in rows.into_iter().enumerate() {
            let key = gtk::Label::new(Some(&k));
            key.add_css_class("kv-key");
            key.set_xalign(0.0);
            key.set_halign(gtk::Align::Start);
            key.set_valign(gtk::Align::Start);
            let val = gtk::Label::new(Some(&v));
            val.add_css_class("kv-val");
            val.set_xalign(0.0);
            val.set_halign(gtk::Align::Start);
            val.set_hexpand(true);
            val.set_wrap(true);
            val.set_selectable(true);
            grid.attach(&key, 0, i as i32, 1, 1);
            grid.attach(&val, 1, i as i32, 1, 1);
        }
        let page_label = gtk::Label::new(Some(tr(tab)));
        notebook.append_page(&grid, Some(&page_label));
    }
    d.body.append(&notebook);
    d.button(tr("close"), true, || {});
    d.present();
}

/// WinUI-style "Select columns" dialog with checkboxes and OK / Cancel.
pub fn select_columns_dialog(
    parent: &gtk::Window,
    columns: Vec<ColumnSpec>,
    on_ok: impl Fn(Vec<ColumnId>) + 'static,
) {
    let list_height =
        (columns.iter().filter(|c| c.id != ColumnId::Name).count() as i32 * 30).clamp(120, 420);
    let d = WinDialog::new(tr("select_columns"), parent, 400, list_height + 190);
    let hint = gtk::Label::new(Some(tr("select_columns_hint")));
    hint.add_css_class("dlg-hint");
    hint.set_wrap(true);
    hint.set_xalign(0.0);
    hint.set_hexpand(true);
    d.body.append(&hint);

    let list = gtk::Box::new(gtk::Orientation::Vertical, 2);
    list.add_css_class("dlg-list");
    let mut checks: Vec<(ColumnId, gtk::CheckButton)> = Vec::new();
    for c in columns.iter().filter(|c| c.id != ColumnId::Name) {
        let cb = gtk::CheckButton::with_label(c.id.label());
        cb.add_css_class("dlg-check");
        cb.set_active(c.visible);
        list.append(&cb);
        checks.push((c.id, cb));
    }
    let scroll = gtk::ScrolledWindow::new();
    scroll.set_policy(gtk::PolicyType::Never, gtk::PolicyType::Automatic);
    scroll.set_vexpand(true);
    scroll.set_hexpand(true);
    scroll.set_child(Some(&list));
    d.body.append(&scroll);

    let checks = Rc::new(checks);
    let checks_cb = checks.clone();
    d.button(tr("cancel"), false, || {});
    d.button(tr("ok"), true, move || {
        let visible: Vec<ColumnId> = checks_cb
            .iter()
            .filter(|(_, cb)| cb.is_active())
            .map(|(id, _)| *id)
            .collect();
        on_ok(visible);
    });
    d.present();
}
