use super::*;
use crate::device_settings::t;

impl BrightnessPane {
    pub(super) fn refresh(self: &Rc<Self>) {
        if WRITING.get() || self.reading.replace(true) {
            return;
        }
        let weak = Rc::downgrade(self);
        glib::MainContext::default().spawn_local(async move {
            let snapshot = read_snapshot().await;
            if let Some(pane) = weak.upgrade() {
                pane.reading.set(false);
                pane.receive(snapshot);
                pane.try_write();
            }
        });
    }

    fn receive(&self, snapshot: Snapshot) {
        let previous_target = self.current().map(|(target, _)| target);
        let model = self
            .devices
            .model()
            .and_downcast::<gtk::StringList>()
            .unwrap();
        let names = snapshot
            .devices
            .iter()
            .map(|device| device.name.as_str())
            .collect::<Vec<_>>();
        let selected = self
            .selected_name
            .borrow()
            .as_deref()
            .and_then(|name| names.iter().position(|item| *item == name))
            .or_else(|| (!names.is_empty()).then_some(0));
        self.syncing.set(true);
        if model.n_items() as usize != names.len()
            || names
                .iter()
                .enumerate()
                .any(|(index, name)| model.string(index as u32).as_deref() != Some(*name))
        {
            model.splice(0, model.n_items(), &names);
        }
        self.devices
            .set_selected(selected.map_or(gtk::INVALID_LIST_POSITION, |index| index as u32));
        if let Some(index) = selected {
            self.selected_name.replace(Some(names[index].to_owned()));
        }
        self.syncing.set(false);

        let previous = self.snapshot.replace(snapshot);
        let snapshot = self.snapshot.borrow();
        if (previous.owner != snapshot.owner || previous.session != snapshot.session)
            && matches!(snapshot.access, Access::Ready)
        {
            self.denied.borrow_mut().clear();
        }
        drop(snapshot);
        let current = self.current();
        if previous_target.as_ref() != current.as_ref().map(|(target, _)| target) {
            self.message.set(None);
        }
        let edit_stale = self.queued.borrow().as_ref().is_some_and(|edit| {
            !current
                .as_ref()
                .is_some_and(|(target, _)| *target == edit.target && !self.denied(target))
        });
        if edit_stale {
            self.cancel_edit();
        }
        self.render();
    }
}

impl BrightnessPane {
    pub(super) fn queue_edit(self: &Rc<Self>, percent: u32) {
        let Some((target, _)) = self.current().filter(|(target, _)| !self.denied(target)) else {
            return;
        };
        self.cancel_edit();
        self.queued.replace(Some(Change { target, percent }));
        self.message.set(None);
        self.render();
        let weak = Rc::downgrade(self);
        self.debounce
            .replace(Some(glib::timeout_add_local_once(EDIT_DELAY, move || {
                if let Some(pane) = weak.upgrade() {
                    pane.debounce.take();
                    pane.try_write();
                }
            })));
    }

    pub(super) fn cancel_edit(&self) {
        self.queued.take();
        if let Some(source) = self.debounce.take() {
            source.remove();
        }
    }

    fn try_write(self: &Rc<Self>) {
        if self.debounce.borrow().is_some() || self.reading.get() || WRITING.get() {
            return;
        }
        let Some(edit) = self.queued.take() else {
            return;
        };
        let eligible = self.current().is_some_and(|(target, percent)| {
            edit.target == target && edit.percent != percent && !self.denied(&target)
        });
        if !eligible {
            self.render();
            return;
        }
        let parameters = (
            edit.target.owner.as_str(),
            edit.target.session.as_str(),
            edit.target.name.as_str(),
            edit.target.identity.as_str(),
            edit.target.max,
            edit.percent,
        )
            .to_variant();
        self.in_flight.replace(Some(edit));
        WRITING.set(true);
        let weak = Rc::downgrade(self);
        glib::MainContext::default().spawn_local(async move {
            let result = call("SetBrightness", Some(parameters), 12000).await;
            let snapshot = if weak.strong_count() > 0 {
                Some(read_snapshot().await)
            } else {
                None
            };
            WRITING.set(false);
            if let (Some(pane), Some(snapshot)) = (weak.upgrade(), snapshot) {
                pane.finish_write(snapshot, result.as_ref().err().map(write_error));
            }
        });
    }

    fn finish_write(self: &Rc<Self>, snapshot: Snapshot, error: Option<WriteError>) {
        let Some(edit) = self.in_flight.take() else {
            return;
        };
        self.receive(snapshot);
        if let Some(error) = error {
            let current = self.current();
            if matches!(error, WriteError::PermissionDenied) {
                if current.is_some_and(|(target, _)| target == edit.target) {
                    self.cancel_edit();
                }
                self.denied.borrow_mut().push(edit.target);
            } else if current.is_some_and(|(target, _)| target == edit.target) {
                self.cancel_edit();
                self.message.set(Some(match error {
                    WriteError::PermissionDenied => t(
                        "Нет разрешения на изменение яркости",
                        "Permission denied when changing brightness",
                    ),
                    WriteError::Conflict => {
                        t("Состояние подсветки изменилось", "Backlight state changed")
                    }
                    WriteError::Failed => {
                        t("Не удалось изменить яркость", "Could not change brightness")
                    }
                }));
            }
            self.render();
        }
        self.try_write();
    }
}

fn write_error(error: &glib::Error) -> WriteError {
    let name = gio::DBusError::remote_error(error);
    match name.as_deref().and_then(|name| name.rsplit('.').next()) {
        Some("PermissionDenied" | "AccessDenied" | "NotAuthorized") => WriteError::PermissionDenied,
        Some("Conflict") => WriteError::Conflict,
        _ => WriteError::Failed,
    }
}

async fn read_snapshot() -> Snapshot {
    call("GetBrightness", None, 7000)
        .await
        .ok()
        .and_then(|reply| reply.get::<(String,)>())
        .and_then(|(text,)| toml::from_str(&text).ok())
        .unwrap_or_default()
}

async fn call(
    method: &str,
    parameters: Option<glib::Variant>,
    timeout: i32,
) -> Result<glib::Variant, glib::Error> {
    let connection = gio::bus_get_future(gio::BusType::Session).await?;
    connection
        .call_future(
            Some(BUS),
            PATH,
            BUS,
            method,
            parameters.as_ref(),
            None,
            gio::DBusCallFlags::NO_AUTO_START,
            timeout,
        )
        .await
}
