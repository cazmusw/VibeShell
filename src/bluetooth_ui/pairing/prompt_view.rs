use super::*;
use crate::device_settings::{device_format, t};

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
            Some("confirm") => device_format!(
                "Подтвердите, что на устройстве «{identity}» показан код {}.",
                "Confirm that device “{identity}” shows code {}.",
                prompt.unwrap().code
            ),
            Some("authorize") => device_format!(
                "Разрешить сопряжение с устройством «{identity}»?",
                "Allow pairing with “{identity}”?"
            ),
            Some("pin") => device_format!(
                "Введите PIN-код устройства «{identity}».",
                "Enter the PIN for “{identity}”."
            ),
            Some("passkey") => device_format!(
                "Введите цифровой код устройства «{identity}».",
                "Enter the numeric passkey for “{identity}”."
            ),
            Some("display") => device_format!(
                "Введите код {} на устройстве «{identity}» и подтвердите ввод на нём.",
                "Enter {} on “{identity}” and confirm on that device.",
                prompt.unwrap().code
            ),
            _ if pairing.cancelling => device_format!(
                "Отмена сопряжения с устройством «{identity}»…",
                "Cancelling pairing with “{identity}”…"
            ),
            _ => device_format!(
                "Сопряжение с устройством «{identity}»…",
                "Pairing with “{identity}”…"
            ),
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
            let reject = gtk::Button::with_label(t("Отклонить", "Reject"));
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
                    t("Цифровой код", "Numeric passkey")
                } else {
                    t("PIN-код", "PIN")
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
                t("Отправить", "Send")
            } else {
                t("Подтвердить", "Confirm")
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
            let cancel = gtk::Button::with_label(t("Отмена", "Cancel"));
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
