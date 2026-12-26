use super::{Center, fields};
use gtk::{gio, glib, prelude::*};
use std::rc::Rc;
const BUS: &str = "org.mosaic.Shell1";
const PATH: &str = "/org/mosaic/Shell1";

#[derive(Clone)]
pub struct Snapshot {
    pub rev: u64,
    pub cfg: toml::Value,
}
impl Snapshot {
    fn parse(value: &glib::Variant) -> Result<Self, String> {
        let (rev, raw) = value
            .get::<(u64, String)>()
            .ok_or("Unexpected configuration reply")?;
        if raw.len() > 65_536 {
            return Err("Configuration exceeds 64 KiB".into());
        }
        let cfg: toml::Value = toml::from_str(&raw).map_err(|e| format!("{e}"))?;
        Ok(Self { rev, cfg })
    }
}
impl Center {
    pub fn connect(self: &Rc<Self>) {
        let weak = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let bus = gio::bus_get_future(gio::BusType::Session).await;
            let Some(s) = weak.upgrade() else { return };
            let Ok(bus) = bus else {
                s.disconnected();
                return;
            };
            let weak = Rc::downgrade(&s);
            let config = bus.subscribe_to_signal(
                Some(BUS),
                Some(BUS),
                Some("ConfigChanged"),
                Some(PATH),
                None,
                gio::DBusSignalFlags::NONE,
                move |sig| {
                    if let Some(s) = weak.upgrade()
                        && let Ok(next) = Snapshot::parse(sig.parameters)
                    {
                        s.accept(next);
                    }
                },
            );
            let weak = Rc::downgrade(&s);
            let owner = bus.subscribe_to_signal(
                Some("org.freedesktop.DBus"),
                Some("org.freedesktop.DBus"),
                Some("NameOwnerChanged"),
                Some("/org/freedesktop/DBus"),
                Some(BUS),
                gio::DBusSignalFlags::NONE,
                move |_| {
                    if let Some(s) = weak.upgrade() {
                        s.disconnected();
                        s.refresh();
                    }
                },
            );
            s.subs.replace(vec![config, owner]);
            s.bus.replace(Some(bus));
            s.refresh();
        });
    }
    fn disconnected(&self) {
        self.epoch.set(self.epoch.get().wrapping_add(1));
        self.cfg.take();
        self.queued.borrow_mut().clear();
        self.in_flight.take();
        self.busy.set(false);
        self.sync();
        self.status(self.t(
            "Служба Mosaic недоступна. Сведения о системе по-прежнему доступны.",
            "Mosaic Shell is unavailable. System information is still available.",
        ));
    }
    fn accept(&self, next: Snapshot) {
        if let Some(old) = self.cfg.borrow().as_ref() {
            if old.rev > next.rev {
                return;
            }
            if old.rev != next.rev {
                let mut recent = self.recent.borrow_mut();
                for f in fields::FIELDS
                    .iter()
                    .filter(|f| fields::value(&next.cfg, f.key) != fields::value(&old.cfg, f.key))
                {
                    recent.retain(|key| *key != f.key);
                    recent.insert(0, f.key);
                }
                recent.truncate(6);
            }
        }
        self.cfg.replace(Some(next));
        self.sync();
    }
    pub fn refresh(self: &Rc<Self>) {
        let Some(bus) = self.bus.borrow().clone() else {
            return;
        };
        let weak = Rc::downgrade(self);
        let epoch = self.epoch.get();
        glib::spawn_future_local(async move {
            let result = call(&bus, "GetConfig", None).await;
            if let Some(s) = weak.upgrade()
                && s.epoch.get() == epoch
            {
                match result.and_then(|v| Snapshot::parse(&v)) {
                    Ok(next) => {
                        s.accept(next);
                        s.status("");
                    }
                    Err(_) => s.disconnected(),
                }
            }
        });
    }
    pub fn patch(self: &Rc<Self>, key: &str, val: toml::Value) {
        if self.syncing.get() {
            return;
        }
        if self.busy.get() {
            let mut queue = self.queued.borrow_mut();
            queue.retain(|(old, _)| old != key);
            queue.push((key.to_owned(), val));
            drop(queue);
            self.sync();
            return;
        }
        let rev = self.cfg.borrow().as_ref().map(|c| c.rev);
        if let Some(rev) = rev {
            self.in_flight.replace(Some(key.to_owned()));
            self.mutate("ApplyPatch", (rev, format!("{key}={val}")).to_variant());
        }
    }
    pub fn mutate(self: &Rc<Self>, name: &'static str, params: glib::Variant) {
        if self.busy.replace(true) {
            self.status(self.t(
                "Дождитесь сохранения предыдущего изменения.",
                "Wait for the previous change to finish.",
            ));
            return;
        }
        let Some(bus) = self.bus.borrow().clone() else {
            self.busy.set(false);
            self.in_flight.take();
            self.sync();
            return;
        };
        self.sync();
        let weak = Rc::downgrade(self);
        let epoch = self.epoch.get();
        glib::spawn_future_local(async move {
            let reply = call(&bus, name, Some(&params)).await;
            let Some(s) = weak.upgrade() else { return };
            if s.epoch.get() != epoch {
                return;
            }
            s.busy.set(false);
            s.in_flight.take();
            match reply.and_then(|v| Snapshot::parse(&v)) {
                Ok(next) => {
                    s.accept(next);
                    // A newer ConfigChanged can precede this older method reply.
                    // Even then, recompute sensitivity now that the row is no longer in-flight.
                    s.sync();
                    s.status(s.t("Изменения применены.", "Changes applied."));
                    let next = {
                        let mut queue = s.queued.borrow_mut();
                        if queue.is_empty() {
                            None
                        } else {
                            Some(queue.remove(0))
                        }
                    };
                    if let Some((key, value)) = next {
                        s.patch(&key, value);
                    }
                }
                Err(e) => {
                    s.queued.borrow_mut().clear();
                    s.sync();
                    s.status(&format!(
                        "{}: {e}",
                        s.t("Не удалось применить изменение", "Could not apply change")
                    ));
                }
            }
        });
    }
    pub fn sync(&self) {
        self.syncing.set(true);
        let snap = self.cfg.borrow();
        let editable = snap.is_some() && !self.managed;
        for bind in self.bindings.borrow().iter() {
            bind(snap.as_ref(), editable);
        }
        self.syncing.set(false);
    }
}
pub async fn call(
    bus: &gio::DBusConnection,
    method: &str,
    params: Option<&glib::Variant>,
) -> Result<glib::Variant, String> {
    bus.call_future(
        Some(BUS),
        PATH,
        BUS,
        method,
        params,
        None,
        gio::DBusCallFlags::NO_AUTO_START,
        5000,
    )
    .await
    .map_err(|e| e.message().to_string())
}
