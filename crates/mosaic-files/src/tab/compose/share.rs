//! Explicit local handoff only: copy selected URIs or open an unsent mail draft.
use super::Tab;
use crate::locale::tr;
use gtk::{gio, glib, prelude::*};
use std::ffi::OsStr;
use std::rc::Rc;

pub(super) fn install(tab: &Rc<Tab>) {
    let group = gio::SimpleActionGroup::new();
    let action = gio::SimpleAction::new("open", None);
    action.set_enabled(tab.copy.is_sensitive());
    // Copy and share both require a current local selection and an idle tab.
    let enabled = action.downgrade();
    tab.copy.connect_sensitive_notify(move |copy| {
        if let Some(action) = enabled.upgrade() {
            action.set_enabled(copy.is_sensitive());
        }
    });
    let owner = Rc::downgrade(tab);
    action.connect_activate(move |_, _| {
        let Some(tab) = owner.upgrade() else {
            return;
        };
        let Some(window) = tab.parent_window() else {
            return;
        };
        let files = tab.selected_files();
        if files.is_empty() || !tab.copy.is_sensitive() {
            return;
        }
        let paths: Option<Vec<_>> = files.iter().map(gio::File::path).collect();
        let selection = tab.selection.selection();
        let regular = (0..selection.size()).all(|i| {
            tab.selection
                .item(selection.nth(i as u32))
                .and_downcast::<glib::BoxedAnyObject>()
                .is_some_and(|row| row.borrow::<crate::filesystem::FileEntry>().size.is_some())
        });
        let mailer = if regular {
            glib::find_program_in_path("xdg-email")
        } else {
            None
        };
        let mut choices = vec![tr("Отмена"), tr("Скопировать адреса")];
        if mailer.is_some() && paths.is_some() {
            choices.push(tr("Создать письмо"));
        }
        let dialog = gtk::AlertDialog::builder()
            .message(tr("Поделиться"))
            .detail(format!("{}: {}", tr("Выбрано объектов"), files.len()))
            .buttons(choices)
            .cancel_button(0)
            .default_button(0)
            .modal(true)
            .build();
        let owner = Rc::downgrade(&tab);
        glib::spawn_future_local(async move {
            match dialog.choose_future(Some(&window)).await {
                Ok(1) => {
                    let uris: Vec<_> = files.iter().map(gio::File::uri).collect();
                    let text = uris
                        .iter()
                        .map(|u| u.as_str())
                        .collect::<Vec<_>>()
                        .join("\n");
                    window.clipboard().set_text(&text);
                }
                Ok(2) => {
                    let (Some(mailer), Some(paths)) = (mailer, paths) else {
                        return;
                    };
                    let mut args = vec![mailer.as_os_str()];
                    for path in &paths {
                        args.extend([OsStr::new("--attach"), path.as_os_str()]);
                    }
                    let process = gio::Subprocess::newv(&args, gio::SubprocessFlags::NONE);
                    let result = match process {
                        Ok(process) => process.wait_check_future().await,
                        Err(error) => Err(error),
                    };
                    if let Err(error) = result
                        && let Some(tab) = owner.upgrade()
                    {
                        tab.show_error(tr("Не удалось открыть почтовое приложение"), &error);
                    }
                }
                _ => {}
            }
        });
    });
    group.add_action(&action);
    tab.page.insert_action_group("files-share", Some(&group));
}
