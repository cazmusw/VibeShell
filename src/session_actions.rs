mod commands;

use commands::Action;
pub(crate) use commands::quick_lock;

use gtk::{glib, prelude::*};
use std::{cell::Cell, path::PathBuf, rc::Rc};

thread_local! {
    static ACTION_PENDING: Cell<bool> = const { Cell::new(false) };
}

pub(crate) fn attach(header: &gtk::HeaderBar, body: &gtk::Box, socket: Option<PathBuf>) {
    // Keep the confirmation on the layer surface that already owns keyboard focus.
    let prompt = gtk::Box::new(gtk::Orientation::Vertical, 8);
    prompt.set_margin_top(12);
    prompt.set_margin_start(20);
    prompt.set_margin_end(20);
    prompt.set_visible(false);
    let question = gtk::Label::new(None);
    question.set_wrap(true);
    question.set_xalign(0.);
    prompt.append(&question);
    let controls = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    controls.set_halign(gtk::Align::End);
    let cancel = gtk::Button::with_label("Отмена");
    let confirm = gtk::Button::new();
    confirm.add_css_class("session-confirm");
    controls.append(&cancel);
    controls.append(&confirm);
    prompt.append(&controls);
    body.append(&prompt);

    let notice = gtk::Label::new(None);
    notice.set_wrap(true);
    notice.set_margin_start(20);
    notice.set_margin_end(20);
    notice.set_visible(false);
    body.append(&notice);

    let selected = Rc::new(Cell::new(None::<Action>));
    let menu = gtk::MenuButton::builder().label("Сеанс").build();
    let popover = gtk::Popover::new();
    popover.add_css_class("mosaic-popup");
    let items = gtk::Box::new(gtk::Orientation::Vertical, 4);
    popover.set_child(Some(&items));
    menu.set_popover(Some(&popover));
    header.pack_end(&menu);
    for (action, label, title) in [
        (Action::Lock, "Блокировка", "Заблокировать экран?"),
        (
            Action::Sleep,
            "Сон",
            "Заблокировать экран и перевести компьютер в сон?",
        ),
        (
            Action::Logout,
            "Выйти из сеанса",
            "Завершить сеанс? Открытые приложения закроются.",
        ),
        (
            Action::Reboot,
            "Перезагрузить",
            "Перезагрузить компьютер? Открытые приложения закроются.",
        ),
        (
            Action::PowerOff,
            "Выключить",
            "Выключить компьютер? Открытые приложения закроются.",
        ),
    ] {
        let button = gtk::Button::with_label(label);
        items.append(&button);
        let selected = selected.clone();
        let popover = popover.downgrade();
        let prompt = prompt.downgrade();
        let question = question.downgrade();
        let confirm = confirm.downgrade();
        let cancel = cancel.downgrade();
        button.connect_clicked(move |_| {
            if let Some(popover) = popover.upgrade() {
                popover.popdown();
            }
            let (Some(prompt), Some(question), Some(confirm), Some(cancel)) = (
                prompt.upgrade(),
                question.upgrade(),
                confirm.upgrade(),
                cancel.upgrade(),
            ) else {
                return;
            };
            if !ACTION_PENDING.with(Cell::get) {
                selected.set(Some(action));
                question.set_text(title);
                confirm.set_label(label);
                if matches!(action, Action::Logout | Action::Reboot | Action::PowerOff) {
                    confirm.add_css_class("destructive-action");
                } else {
                    confirm.remove_css_class("destructive-action");
                }
                prompt.set_visible(true);
                cancel.grab_focus();
            }
        });
    }

    let selection = selected.clone();
    let weak_prompt = prompt.downgrade();
    cancel.connect_clicked(move |_| {
        selection.set(None);
        if let Some(prompt) = weak_prompt.upgrade() {
            prompt.set_visible(false);
        }
    });
    let prompt = prompt.downgrade();
    let notice = notice.downgrade();
    confirm.connect_clicked(move |_| {
        let Some(action) = selected.take() else {
            return;
        };
        let (Some(prompt), Some(notice)) = (prompt.upgrade(), notice.upgrade()) else {
            return;
        };
        prompt.set_visible(false);
        notice.set_visible(false);
        if ACTION_PENDING.with(|pending| pending.replace(true)) {
            return;
        }
        let notice = notice.downgrade();
        let socket = socket.clone();
        glib::spawn_future_local(async move {
            let result = action.execute(socket.as_deref()).await;
            ACTION_PENDING.with(|pending| pending.set(false));
            if let Err(failure) = result {
                crate::diagnostics::event("shell", "session_action_failed", 1);
                if let Some(notice) = notice.upgrade() {
                    notice.set_text(failure.message());
                    notice.set_visible(true);
                }
            }
        });
    });
}
