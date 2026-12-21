use super::*;

impl Manager {
    pub(super) fn load(self: &Rc<Self>, id: u64, parent: i32, prepare: bool) {
        let Some(a) = self.active.borrow().clone().filter(|a| a.id == id) else {
            return;
        };
        a.loading.set(true);
        if self.pending.replace(true) {
            let mut queued = self.queued.borrow_mut();
            let prepare = prepare
                || queued
                    .as_ref()
                    .is_some_and(|(old_id, old_parent, old_prepare)| {
                        *old_id == id && *old_parent == parent && *old_prepare
                    });
            *queued = Some((id, parent, prepare));
            return;
        }
        let Some(conn) = self.conn.borrow().clone() else {
            self.pending.set(false);
            return;
        };
        let weak = Rc::downgrade(self);
        let key = a.key.clone();
        glib::MainContext::default().spawn_local(async move {
            let result = conn
                .call_future(
                    Some(API),
                    PATH,
                    API,
                    "GetMenu",
                    Some(&(key, parent, prepare).to_variant()),
                    None,
                    gio::DBusCallFlags::NO_AUTO_START,
                    4000,
                )
                .await;
            let Some(m) = weak.upgrade() else { return };
            m.pending.set(false);
            let current = m.current(id);
            let queued = m.queued.borrow_mut().take();
            if let Some(a) = current
                && queued.is_none()
            {
                a.loading.set(false);
                if let Ok(value) = result
                    && let Some((available, token, revision, rows)) =
                        value.get::<(bool, u64, u32, Vec<RowWire>)>()
                {
                    if !available {
                        let anchor = a.anchor.upgrade();
                        let key = a.key.clone();
                        m.close();
                        if let Some(anchor) = anchor
                            && anchor.is_mapped()
                            && let Some(f) = m.fallback.borrow().as_ref()
                        {
                            f(&key, &anchor);
                        }
                    } else {
                        a.token.set(token);
                        a.revision.set(revision);
                        *a.rows.borrow_mut() = rows.into_iter().map(MenuRow::from_wire).collect();
                        a.error.borrow_mut().clear();
                        m.render(&a);
                    }
                } else {
                    *a.error.borrow_mut() =
                        "Меню недоступно или изменилось во время загрузки".into();
                    a.rows.borrow_mut().clear();
                    m.message(&a, "Не удалось загрузить меню");
                    if a.anchor.upgrade().is_some_and(|b| b.is_mapped()) {
                        if let Some(panel) = a.panel.upgrade() {
                            panel.set_keyboard_mode(KeyboardMode::Exclusive);
                        }
                        a.popup.popup();
                        a.popup.grab_focus();
                    } else {
                        m.close();
                    }
                }
            }
            if let Some((id, parent, prepare)) = queued {
                m.load(id, parent, prepare);
            }
        });
    }
}

impl Manager {
    pub(super) fn event(&self, a: &Active, token: u64, id: i32, event: &str) {
        if token == 0 {
            return;
        }
        let Some(conn) = self.conn.borrow().clone() else {
            return;
        };
        let args = (
            a.key.clone(),
            token,
            id,
            event,
            (glib::monotonic_time() / 1000) as u32,
        )
            .to_variant();
        let clicked = event == "clicked";
        let error = self.last_error.clone();
        let serial = self.serial.clone();
        let expected = a.id + 1;
        let anchor = a.anchor.clone();
        glib::MainContext::default().spawn_local(async move {
            if conn
                .call_future(
                    Some(API),
                    PATH,
                    API,
                    "MenuEvent",
                    Some(&args),
                    None,
                    gio::DBusCallFlags::NO_AUTO_START,
                    2500,
                )
                .await
                .is_err()
                && clicked
                && serial.get() == expected
            {
                *error.borrow_mut() = "Не удалось выполнить пункт меню".into();
                if let Some(b) = anchor.upgrade() {
                    b.set_tooltip_text(Some("Не удалось выполнить пункт меню"));
                }
            }
        });
    }
}
