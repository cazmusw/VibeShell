use super::ProfilePane;
use crate::{
    audio::{BUS, PATH},
    network::WifiProfiles,
};
use gtk::{gio, glib, prelude::*};
use gtk4_layer_shell::{KeyboardMode, Layer, LayerShell};
use std::rc::Rc;

impl ProfilePane {
    pub fn load(self: &Rc<Self>, notice: Option<&'static str>) {
        if self.busy.get() {
            return;
        }
        self.offer.borrow_mut().take();
        while let Some(row) = self.list.first_child() {
            self.list.remove(&row);
        }
        self.status.set_text(notice.unwrap_or("Загрузка профилей…"));
        self.set_busy(true);
        let weak = Rc::downgrade(self);
        glib::MainContext::default().spawn_local(async move {
            let result = call("GetWifiProfiles", None, 6500).await.and_then(|reply| {
                reply
                    .get::<(String,)>()
                    .and_then(|(text,)| toml::from_str::<WifiProfiles>(&text).ok())
                    .ok_or_else(|| {
                        glib::Error::new(gio::IOErrorEnum::InvalidData, "invalid profile list")
                    })
            });
            if let Some(pane) = weak.upgrade() {
                pane.set_busy(false);
                match result {
                    Ok(profiles) => pane.render(profiles, notice),
                    Err(_) => pane.status.set_text(if notice.is_some() {
                        "Профиль удалён. Не удалось обновить список"
                    } else {
                        "Не удалось загрузить профили NetworkManager"
                    }),
                }
            }
        });
    }
}

impl ProfilePane {
    pub(super) fn delete(self: &Rc<Self>) {
        let Some((owner, profile)) = self.offer.borrow_mut().take() else {
            return;
        };
        let parameters = (
            owner,
            profile.path,
            profile.uuid,
            profile.name,
            profile.ssid,
        )
            .to_variant();
        self.set_busy(true);
        self.status.set_text("Удаление профиля…");
        // Give a system authorization dialog access to the keyboard and the foreground.
        let surface = self
            .widget
            .root()
            .and_downcast::<gtk::Window>()
            .map(|window| {
                let previous = (window.layer(), window.keyboard_mode());
                window.set_keyboard_mode(KeyboardMode::None);
                window.set_layer(Layer::Bottom);
                (window.downgrade(), previous)
            });
        let weak = Rc::downgrade(self);
        glib::MainContext::default().spawn_local(async move {
            let result = call("ForgetWifi", Some(parameters), 55000).await;
            if let Some((surface, (layer, keyboard))) = surface
                && let Some(window) = surface.upgrade().filter(|window| window.is_visible())
            {
                window.set_layer(layer);
                window.set_keyboard_mode(keyboard);
            }
            if let Some(pane) = weak.upgrade() {
                pane.set_busy(false);
                match result {
                    Ok(_) => pane.load(Some("Профиль удалён")),
                    Err(error) => {
                        let name = gio::DBusError::remote_error(&error);
                        let detail = match name.as_deref().and_then(|name| name.rsplit('.').next())
                        {
                            Some("PermissionDenied") => "NetworkManager запретил удаление",
                            Some("Conflict" | "NoSavedProfile" | "UnknownObject") => {
                                "Профиль изменился. Обновите список"
                            }
                            _ => "Не удалось подтвердить удаление. Обновите список",
                        };
                        pane.status.set_text(detail);
                    }
                }
            }
        });
    }
}

async fn call(
    method: &str,
    parameters: Option<glib::Variant>,
    timeout: i32,
) -> Result<glib::Variant, glib::Error> {
    gio::bus_get_future(gio::BusType::Session)
        .await?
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
