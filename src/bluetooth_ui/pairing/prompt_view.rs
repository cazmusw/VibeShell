use super::*;

impl BluetoothPane {
    pub(in crate::bluetooth_ui) fn render_pairing(self: &Rc<Self>) {
        let state = self.pairing.borrow();
        let Some(pairing) = state.as_ref() else {
            return;
        };
        let token = pairing.token;
        let identity = &pairing.identity;
        let prompt = pairing.visible_prompt();
        let kind = prompt.map(|prompt| prompt.kind.as_str());
        let description = match kind {
            Some("confirm") => format!(
                "Подтвердите, что на устройстве «{identity}» показан код {}.",
                prompt.unwrap().code
            ),
            Some("authorize") => format!("Разрешить сопряжение с устройством «{identity}»?"),
            Some("pin") => format!("Введите PIN-код устройства «{identity}»."),
            Some("passkey") => format!("Введите цифровой код устройства «{identity}»."),
            Some("display") => format!(
                "Введите код {} на устройстве «{identity}» и подтвердите ввод на нём.",
                prompt.unwrap().code
            ),
            _ if pairing.cancelling => format!("Отмена сопряжения с устройством «{identity}»…"),
            _ => format!("Сопряжение с устройством «{identity}»…"),
        };
        let (description, actions) = self.inline_controls(&description);
        self.inline.append(&description);
        if let Some(feedback) = pairing.feedback {
            let (label, _) = self.inline_controls(feedback);
            self.inline.append(&label);
        }
        let mut focus = None;
        if let Some(prompt) = prompt.filter(|prompt| {
            matches!(
                prompt.kind.as_str(),
                "confirm" | "authorize" | "pin" | "passkey"
            )
        }) {
            let id = prompt.id;
            let reject = gtk::Button::with_label("Отклонить");
            let weak = Rc::downgrade(self);
            reject.connect_clicked(move |_| {
                if let Some(pane) = weak.upgrade() {
                    pane.respond_pairing(token, id, false, "");
                }
            });
            actions.append(&reject);
            let passkey = prompt.kind == "passkey";
            let entry = matches!(prompt.kind.as_str(), "pin" | "passkey").then(|| {
                let entry = gtk::Entry::new();
                let hint = if passkey {
                    "Цифровой код"
                } else {
                    "PIN-код"
                };
                entry.set_placeholder_text(Some(hint));
                entry.update_property(&[gtk::accessible::Property::Label(hint)]);
                entry.set_max_length(if passkey { 6 } else { 16 });
                if passkey {
                    entry.set_input_purpose(gtk::InputPurpose::Digits);
                }
                self.inline.append(&entry);
                entry
            });
            let accept = gtk::Button::with_label(if entry.is_some() {
                "Отправить"
            } else {
                "Подтвердить"
            });
            if let Some(entry) = &entry {
                accept.set_sensitive(false);
                let weak_button = accept.downgrade();
                entry.connect_changed(move |entry| {
                    if let Some(button) = weak_button.upgrade() {
                        button.set_sensitive(valid_code(&entry.text(), passkey));
                    }
                });
            }
            focus = entry.clone();
            let weak = Rc::downgrade(self);
            accept.connect_clicked(move |_| {
                if let Some(pane) = weak.upgrade() {
                    let text = entry.as_ref().map(|entry| entry.text()).unwrap_or_default();
                    if entry.is_none() || valid_code(&text, passkey) {
                        pane.respond_pairing(token, id, true, &text);
                    }
                }
            });
            actions.append(&accept);
        } else {
            let cancel = gtk::Button::with_label("Отмена");
            cancel.set_sensitive(!pairing.cancelling);
            let weak = Rc::downgrade(self);
            cancel.connect_clicked(move |_| {
                if let Some(pane) = weak.upgrade() {
                    pane.cancel_pairing(token);
                }
            });
            actions.append(&cancel);
        }
        self.inline.append(&actions);
        self.inline.set_visible(true);
        if let Some(entry) = focus {
            entry.grab_focus();
        }
    }
}
