use super::state::NoticeKey;
use super::*;

const APPLICATION: &str = "org.freedesktop.Application";

#[derive(Clone, Debug)]
pub(super) struct DesktopSource {
    name: String,
}

impl DesktopSource {
    pub(super) fn parse(hint: &str) -> Option<Self> {
        let name = hint.strip_suffix(".desktop").unwrap_or(hint);
        if name.len() > 255
            || !name.contains('.')
            || !name.split('.').all(|part| {
                let mut bytes = part.bytes();
                bytes
                    .next()
                    .is_some_and(|b| b.is_ascii_alphabetic() || b == b'_')
                    && bytes.all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
            })
        {
            return None;
        }
        Some(Self { name: name.into() })
    }

    pub(super) fn installed(hint: &str) -> Option<Self> {
        let id = Self::parse(hint)?;
        let file = format!("{}.desktop", id.name);
        let info = gio_unix::DesktopAppInfo::new(&file)?;
        (info.id().as_deref() == Some(file.as_str())
            && !info.is_hidden()
            && info.boolean("DBusActivatable"))
        .then_some(id)
    }

    fn object_path(&self) -> String {
        format!("/{}", self.name.replace('.', "/").replace('-', "_"))
    }

    async fn activate(self, bus: gio::DBusConnection, sender: &str, token: Option<String>) -> bool {
        let owner = bus
            .call_future(
                Some("org.freedesktop.DBus"),
                "/org/freedesktop/DBus",
                "org.freedesktop.DBus",
                "GetNameOwner",
                Some(&(self.name.as_str(),).to_variant()),
                None,
                gio::DBusCallFlags::NO_AUTO_START,
                1_000,
            )
            .await
            .ok()
            .and_then(|value| value.get::<(String,)>());
        if !owner
            .as_ref()
            .is_some_and(|(owner,)| same_sender(owner, sender))
        {
            return false;
        }
        let platform: HashMap<_, _> = token
            .into_iter()
            .map(|token| ("activation-token".to_owned(), token.to_variant()))
            .collect();
        // Pin the call to the original unique peer so a new owner cannot receive it.
        bus.call_future(
            Some(sender),
            &self.object_path(),
            APPLICATION,
            "Activate",
            Some(&(platform,).to_variant()),
            None,
            gio::DBusCallFlags::NO_AUTO_START,
            1_000,
        )
        .await
        .is_ok()
    }
}

fn same_sender(owner: &str, sender: &str) -> bool {
    sender.starts_with(':') && owner == sender
}

#[derive(Clone, Debug)]
pub(super) enum OpenTarget {
    Default,
    Source(DesktopSource),
}

pub(super) fn user_activation_token(widget: &impl IsA<gtk::Widget>) -> Option<String> {
    let display = gtk::prelude::WidgetExt::display(widget);
    display.default_seat()?;
    display
        .app_launch_context()
        .startup_notify_id(None::<&gio::AppInfo>, &[])
        .filter(|token| !token.is_empty())
        .map(|token| token.to_string())
}

impl Notifications {
    pub(super) fn source_button(
        self: &Rc<Self>,
        content: &gtk::Box,
        key: NoticeKey,
        summary: &str,
        history: bool,
        status: &gtk::Label,
    ) -> gtk::Button {
        let button = gtk::Button::new();
        button.add_css_class("mosaic-notice-open");
        button.set_hexpand(true);
        button.set_child(Some(content));
        let usable_summary = summary.lines().next().unwrap_or("").trim();
        let name = if usable_summary.is_empty() {
            "Открыть источник уведомления".to_owned()
        } else {
            let short: String = usable_summary.chars().take(80).collect();
            format!("Открыть источник: {short}")
        };
        button.update_property(&[gtk::accessible::Property::Label(&name)]);
        let weak = Rc::downgrade(self);
        let status = status.downgrade();
        let pending = Rc::new(Cell::new(false));
        button.connect_clicked(move |button| {
            if pending.get() {
                return;
            }
            let Some(server) = weak.upgrade() else { return };
            let target = server.state.borrow().open_target(&key);
            let close_history = {
                let window = history
                    .then(|| button.root().and_downcast::<gtk::Window>())
                    .flatten();
                let window = window.map(|window| window.downgrade());
                move || {
                    if let Some(window) = window.as_ref().and_then(glib::WeakRef::upgrade) {
                        window.close();
                    }
                }
            };
            let status = status.clone();
            let show_unavailable = move || {
                if let Some(label) = status.upgrade() {
                    label.set_label("Приложение-источник недоступно");
                    label.set_visible(true);
                }
            };
            match target {
                Some(OpenTarget::Default) => {
                    let token = user_activation_token(button);
                    server.dismiss(key.id, 2, Some(("default", token.as_deref())));
                    close_history();
                }
                Some(OpenTarget::Source(source)) => {
                    let Some(bus) = server.bus() else {
                        show_unavailable();
                        return;
                    };
                    let token = user_activation_token(button);
                    let key = key.clone();
                    let weak = Rc::downgrade(&server);
                    let button = button.downgrade();
                    pending.set(true);
                    let pending = pending.clone();
                    glib::spawn_future_local(async move {
                        let opened = source.activate(bus, &key.sender, token).await;
                        pending.set(false);
                        if button.upgrade().is_none() {
                            return;
                        }
                        if opened {
                            if !history && let Some(server) = weak.upgrade() {
                                let still_current = server.state.borrow().has_live_key(&key);
                                if still_current {
                                    server.dismiss(key.id, 2, None);
                                }
                            }
                            close_history();
                        } else {
                            show_unavailable();
                        }
                    });
                }
                None => show_unavailable(),
            }
        });
        button
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn desktop_ids_are_canonical_without_paths_commands_or_urls() {
        let source = DesktopSource::parse("org.example.Note-App.desktop").unwrap();
        assert_eq!(source.name, "org.example.Note-App");
        assert_eq!(source.object_path(), "/org/example/Note_App");
        for invalid in [
            "",
            "Note",
            ":1.19",
            "../org.example.Note.desktop",
            "/tmp/org.example.Note.desktop",
            "https://org.example.Note.desktop",
            "org.example.Note --arg",
            "org..App",
            "org.example.0app",
            "org.example.\nApp",
        ] {
            assert!(DesktopSource::parse(invalid).is_none(), "{invalid:?}");
        }
    }

    #[test]
    fn fallback_only_addresses_the_original_unique_sender() {
        assert!(same_sender(":1.19", ":1.19"));
        assert!(!same_sender(":1.19", ":1.20"));
        assert!(!same_sender("org.example.Note", "org.example.Note"));
        assert!(!same_sender("", ""));
    }
}
