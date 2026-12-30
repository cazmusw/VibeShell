//! Only a user-visible local handoff for a completed, verified archive. No mail is sent.
use super::*;
use std::ffi::OsStr;

pub(super) fn ready(path: PathBuf) {
    glib::idle_add_once(move || {
        let Some(win) = gio::Application::default()
            .and_downcast::<gtk::Application>()
            .and_then(|a| a.active_window())
        else {
            return;
        };
        let mailer = glib::find_program_in_path("xdg-email");
        let mut choices = vec![
            t("Закрыть", "Close"),
            t("Скопировать адрес", "Copy address"),
        ];
        if mailer.is_some() {
            choices.push(t("Создать письмо", "Compose email"));
        }
        let dialog = gtk::AlertDialog::builder()
            .message(t(
                "Архив готов. Как поделиться?",
                "Archive ready. How would you like to share it?",
            ))
            .detail(path.display().to_string())
            .buttons(choices)
            .cancel_button(0)
            .default_button(0)
            .modal(true)
            .build();
        glib::spawn_future_local(async move {
            match dialog.choose_future(Some(&win)).await {
                Ok(1) => win.clipboard().set_text(&gio::File::for_path(&path).uri()),
                Ok(2) => {
                    if let Some(mailer) = mailer {
                        let result = match gio::Subprocess::newv(
                            &[mailer.as_os_str(), OsStr::new("--attach"), path.as_os_str()],
                            gio::SubprocessFlags::NONE,
                        ) {
                            Ok(child) => child.wait_check_future().await,
                            Err(e) => Err(e),
                        };
                        if let Err(e) = result {
                            notify_error(&win, &e.to_string());
                        }
                    }
                }
                _ => {}
            }
        });
    });
}
