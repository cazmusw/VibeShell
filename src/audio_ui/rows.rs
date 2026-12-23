use super::*;
use crate::device_settings::{device_format, t};

pub(super) struct StreamRow {
    index: u32,
    widget: gtk::Box,
    title: gtk::Label,
    output: gtk::DropDown,
    volume: gtk::Scale,
    mute: gtk::CheckButton,
}

pub(super) struct HardwareRow {
    action: &'static str,
    name: String,
    widget: gtk::Box,
    title: gtk::Label,
    selection: gtk::DropDown,
    options: Rc<RefCell<Vec<u32>>>,
}

impl AudioPane {
    pub(super) fn sync_playback(self: &Rc<Self>, state: &AudioState) {
        self.playback_empty.set_visible(state.playback.is_empty());
        let mut rows = self.streams.borrow_mut();
        rows.retain(|row| {
            if state
                .playback
                .iter()
                .any(|stream| stream.index == row.index)
            {
                true
            } else {
                self.playback.remove(&row.widget);
                false
            }
        });
        let volume_timer = self.volume_timer.borrow();
        let mut previous = None;
        for stream in &state.playback {
            let row = if let Some(i) = rows.iter().position(|row| row.index == stream.index) {
                &rows[i]
            } else {
                let row = StreamRow::new(self, stream.index);
                self.playback.append(&row.widget);
                rows.push(row);
                rows.last().unwrap()
            };
            row.sync(
                stream,
                &state.sinks,
                volume_timer
                    .as_ref()
                    .is_some_and(|edit| edit.target == VolumeTarget::Stream(stream.index)),
            );
            self.playback
                .reorder_child_after(&row.widget, previous.as_ref());
            previous = Some(row.widget.clone());
        }
    }

    pub(super) fn sync_hardware(self: &Rc<Self>, state: &AudioState) {
        let mut items = Vec::new();
        for card in &state.cards {
            if !card.profiles.is_empty() {
                items.push((
                    "card-profile",
                    card.name.as_str(),
                    device_format!("Профиль · {}", "Profile · {}", card.description),
                    card.profiles.as_slice(),
                    card.active_profile.as_str(),
                ));
            }
        }
        for (action, title, devices, active) in [
            (
                "sink-port",
                t("Порт выхода", "Output port"),
                state.sinks.as_slice(),
                &state.default_sink,
            ),
            (
                "source-port",
                t("Порт входа", "Input port"),
                state.sources.as_slice(),
                &state.default_source,
            ),
        ] {
            if let Some(device) = devices.iter().find(|device| device.name == *active)
                && !device.ports.is_empty()
            {
                items.push((
                    action,
                    device.name.as_str(),
                    format!("{title} · {}", device.description),
                    device.ports.as_slice(),
                    device.active_port.as_str(),
                ));
            }
        }
        let mut rows = self.hardware_rows.borrow_mut();
        rows.retain(|row| {
            if items
                .iter()
                .any(|(action, name, ..)| row.action == *action && row.name == *name)
            {
                true
            } else {
                self.hardware.remove(&row.widget);
                false
            }
        });
        let mut previous = None;
        for (action, name, title, choices, active) in &items {
            let row = if let Some(i) = rows
                .iter()
                .position(|row| row.action == *action && row.name == *name)
            {
                &rows[i]
            } else {
                let row = HardwareRow::new(self, action, name);
                self.hardware.append(&row.widget);
                rows.push(row);
                rows.last().unwrap()
            };
            row.sync(title, choices, active);
            self.hardware
                .reorder_child_after(&row.widget, previous.as_ref());
            previous = Some(row.widget.clone());
        }
        self.hardware_page.set_visible(!items.is_empty());
    }
}

impl HardwareRow {
    fn new(pane: &Rc<AudioPane>, action: &'static str, name: &str) -> Self {
        let widget = gtk::Box::new(gtk::Orientation::Vertical, 5);
        let title = gtk::Label::new(None);
        title.set_xalign(0.);
        title.set_ellipsize(gtk::pango::EllipsizeMode::End);
        widget.append(&title);
        let selection = gtk::DropDown::from_strings(&[]);
        selection.set_hexpand(true);
        widget.append(&selection);
        let options = Rc::<RefCell<Vec<u32>>>::default();
        let weak = Rc::downgrade(pane);
        let lookup = options.clone();
        let target = name.to_owned();
        selection.connect_selected_notify(move |dropdown| {
            let Some(pane) = weak.upgrade().filter(|pane| !pane.syncing.get()) else {
                return;
            };
            let value = lookup.borrow().get(dropdown.selected() as usize).copied();
            if let Some(value) = value {
                pane.apply(action, target.clone(), value);
            }
        });
        Self {
            action,
            name: name.into(),
            widget,
            title,
            selection,
            options,
        }
    }

    fn sync(&self, title: &str, choices: &[AudioChoice], active: &str) {
        if self.title.text().as_str() != title {
            self.title.set_label(title);
            self.title.set_tooltip_text(Some(title));
            self.selection
                .update_property(&[gtk::accessible::Property::Label(title)]);
        }
        let visible: Vec<_> = choices
            .iter()
            .enumerate()
            .filter(|(_, choice)| choice.available || choice.name == active)
            .collect();
        let labels: Vec<_> = visible
            .iter()
            .map(|(_, choice)| {
                if choice.available {
                    choice.description.clone()
                } else {
                    device_format!("{} (недоступен)", "{} (unavailable)", choice.description)
                }
            })
            .collect();
        *self.options.borrow_mut() = visible.iter().map(|(i, _)| *i as u32).collect();
        let model = self
            .selection
            .model()
            .and_downcast::<gtk::StringList>()
            .unwrap();
        if model.n_items() as usize != labels.len()
            || labels
                .iter()
                .enumerate()
                .any(|(i, label)| model.string(i as u32).as_deref() != Some(label.as_str()))
        {
            let labels: Vec<_> = labels.iter().map(String::as_str).collect();
            model.splice(0, model.n_items(), &labels);
        }
        self.selection.set_selected(
            visible
                .iter()
                .position(|(_, choice)| choice.name == active)
                .map_or(gtk::INVALID_LIST_POSITION, |i| i as u32),
        );
        self.selection.set_sensitive(
            visible
                .iter()
                .any(|(_, choice)| choice.available && choice.name != active),
        );
    }
}

impl StreamRow {
    fn new(pane: &Rc<AudioPane>, index: u32) -> Self {
        let widget = gtk::Box::new(gtk::Orientation::Vertical, 5);
        widget.append(&gtk::Separator::new(gtk::Orientation::Horizontal));
        let title = gtk::Label::new(None);
        title.set_xalign(0.);
        title.set_ellipsize(gtk::pango::EllipsizeMode::End);
        widget.append(&title);
        let output = gtk::DropDown::from_strings(&[]);
        output.set_hexpand(true);
        widget.append(&output);

        let level = gtk::Box::new(gtk::Orientation::Horizontal, 10);
        let volume = AudioPane::volume_scale(t("Громкость приложения", "Application volume"));
        level.append(&volume);
        let mute = gtk::CheckButton::with_label(t("Без звука", "Mute"));
        level.append(&mute);
        widget.append(&level);

        let weak = Rc::downgrade(pane);
        output.connect_selected_notify(move |dropdown| {
            let Some(pane) = weak.upgrade().filter(|p| !p.syncing.get()) else {
                return;
            };
            let output = pane
                .state
                .borrow()
                .sinks
                .get(dropdown.selected() as usize)
                .map(|device| device.name.clone());
            if let Some(output) = output {
                pane.apply("stream-output", output, index);
            }
        });
        let weak = Rc::downgrade(pane);
        volume.connect_value_changed(move |slider| {
            if let Some(pane) = weak
                .upgrade()
                .filter(|p| !p.syncing.get() && !p.pending.get())
            {
                pane.schedule_volume(VolumeTarget::Stream(index), slider.value());
            }
        });
        let weak = Rc::downgrade(pane);
        mute.connect_toggled(move |toggle| {
            if let Some(pane) = weak.upgrade().filter(|p| !p.syncing.get()) {
                pane.apply(
                    "stream-mute",
                    index.to_string(),
                    u32::from(toggle.is_active()),
                );
            }
        });
        Self {
            index,
            widget,
            title,
            output,
            volume,
            mute,
        }
    }

    fn sync(&self, stream: &Playback, sinks: &[Device], volume_pending: bool) {
        let label = match (stream.application.as_str(), stream.media.as_str()) {
            ("", "") => device_format!("Поток {}", "Stream {}", stream.index),
            (app, "") | ("", app) => app.to_owned(),
            (app, media) if app == media => app.to_owned(),
            (app, media) => format!("{app} — {media}"),
        };
        if self.title.text().as_str() != label {
            self.title.set_label(&label);
            self.title.set_tooltip_text(Some(&label));
            self.output
                .update_property(&[gtk::accessible::Property::Label(&device_format!(
                    "Выход — {label}",
                    "Output · {label}"
                ))]);
            self.volume
                .update_property(&[gtk::accessible::Property::Label(&device_format!(
                    "Громкость — {label}",
                    "Volume · {label}"
                ))]);
            self.mute
                .update_property(&[gtk::accessible::Property::Label(&device_format!(
                    "Без звука — {label}",
                    "Mute · {label}"
                ))]);
        }
        AudioPane::sync_dropdown(&self.output, sinks, &stream.output);
        self.output.set_sensitive(!sinks.is_empty());
        self.volume.set_sensitive(stream.volume.is_some());
        if !volume_pending {
            self.volume
                .set_value(f64::from(stream.volume.unwrap_or(0).min(100)));
        }
        self.mute.set_active(stream.muted);
    }
}
