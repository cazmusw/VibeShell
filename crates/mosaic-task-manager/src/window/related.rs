use crate::{
    locale::t,
    processes,
    table::Table,
    workbench::{Workspace, show_text},
};
use gtk::{gio, glib, prelude::*};

fn page(w: &gtk::ApplicationWindow, name: &str) {
    gio::prelude::ActionGroupExt::activate_action(w, "page", Some(&name.to_variant()));
}

/// Window actions are read-only navigation routes. Signals never mutate a process or unit.
pub fn install(
    window: &gtk::ApplicationWindow,
    work: &Workspace,
    search: &gtk::SearchEntry,
    table: &Table,
    mine: &gtk::CheckButton,
    filters: &gtk::DropDown,
) {
    let owner = window.downgrade();
    let entry = search.downgrade();
    let m = mine.downgrade();
    let f = filters.downgrade();
    let tab = table.downgrade();
    let current = work.page.clone();
    let other = gio::SimpleAction::new(
        "show-related-row",
        Some(&<(i32, u64)>::static_variant_type()),
    );
    other.connect_activate(move |_, v| {
        let (Some((pid, start_time)), Some(w), Some(e), Some(t_)) = (
            v.and_then(|v| v.get::<(i32, u64)>()),
            owner.upgrade(),
            entry.upgrade(),
            tab.upgrade(),
        ) else {
            return;
        };
        if !matches!(current.get(), super::Page::Processes | super::Page::Details) {
            return;
        }
        let id = processes::Identity { pid, start_time };
        if !t_.contains_exact(id) {
            show_text(
                &w,
                t("Процесс завершился", "Process exited"),
                t(
                    "Выбранного процесса больше нет в снимке.",
                    "The selected process is no longer in the snapshot.",
                ),
            );
            return;
        }
        page(
            &w,
            if current.get() == super::Page::Details {
                "processes"
            } else {
                "details"
            },
        );
        if let Some(m) = m.upgrade() {
            m.set_active(false);
        }
        if let Some(f) = f.upgrade() {
            f.set_selected(0);
        }
        e.set_text("");
        t_.reveal_exact(id);
        t_.view.grab_focus();
    });
    window.add_action(&other);
    let owner = window.downgrade();
    let box_ = search.downgrade();
    let catalog = work.services.clone();
    let action = gio::SimpleAction::new(
        "related-service",
        Some(&<(bool, String)>::static_variant_type()),
    );
    action.connect_activate(move |_, v| {
        if let (Some((system, unit)), Some(w), Some(s)) = (
            v.and_then(|v| v.get::<(bool, String)>()),
            owner.upgrade(),
            box_.upgrade(),
        ) {
            page(&w, "services");
            s.set_text(&unit);
            catalog.focus_service(system, &unit);
        }
    });
    window.add_action(&action);
    let owner = window.downgrade();
    let box_ = search.downgrade();
    let process_mine = mine.downgrade();
    let process_filters = filters.downgrade();
    let action = gio::SimpleAction::new("related-processes", Some(glib::VariantTy::STRING));
    action.connect_activate(move |_, v| {
        if let (Some(q), Some(w), Some(s)) =
            (v.and_then(|v| v.str()), owner.upgrade(), box_.upgrade())
        {
            page(&w, "details");
            if let Some(m) = process_mine.upgrade() {
                m.set_active(false);
            }
            if let Some(f) = process_filters.upgrade() {
                f.set_selected(0);
            }
            s.set_text(q);
            s.grab_focus();
        }
    });
    window.add_action(&action);
    let owner = window.downgrade();
    let box_ = search.downgrade();
    let tab = table.clone();
    let process_mine = mine.downgrade();
    let process_filters = filters.downgrade();
    let action = gio::SimpleAction::new(
        "service-main",
        Some(&<(bool, String)>::static_variant_type()),
    );
    action.connect_activate(move |_, v| {
        let Some((system, unit)) = v.and_then(|v| v.get::<(bool, String)>()) else {
            return;
        };
        let owner = owner.clone();
        let box_ = box_.clone();
        let table = tab.clone();
        let process_mine = process_mine.clone();
        let process_filters = process_filters.clone();
        let rows = tab.snapshot();
        glib::spawn_future_local(async move {
            let result =
                gio::spawn_blocking(move || processes::service_main(system, &unit, &rows)).await;
            let (Some(w), Some(s)) = (owner.upgrade(), box_.upgrade()) else {
                return;
            };
            match result {
                Ok(Ok(id)) => {
                    page(&w, "details");
                    if let Some(m) = process_mine.upgrade() {
                        m.set_active(false);
                    }
                    if let Some(f) = process_filters.upgrade() {
                        f.set_selected(0);
                    }
                    s.set_text(&format!("pid:{}", id.pid));
                    if !table.pin_process(id) {
                        show_text(
                            &w,
                            t("Процесс завершился", "Process exited"),
                            t(
                                "Снимок устарел. Обновите список служб.",
                                "The snapshot changed. Refresh the services list.",
                            ),
                        );
                    } else {
                        table.view.grab_focus();
                    }
                }
                Ok(Err(e)) => show_text(
                    &w,
                    t("Основной процесс недоступен", "Main process unavailable"),
                    &e.to_string(),
                ),
                Err(_) => show_text(
                    &w,
                    t("Сведения недоступны", "Information unavailable"),
                    t("Операция прервана", "The lookup did not complete"),
                ),
            }
        });
    });
    window.add_action(&action);
}
