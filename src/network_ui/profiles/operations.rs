use super::ProfilePane;
use crate::device_settings::t;
use crate::{
    audio::{BUS, PATH},
    network::WifiProfiles,
};
use gtk::{gio, glib, prelude::*};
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
        self.status
            .set_text(notice.unwrap_or(t("Загрузка профилей…", "Loading profiles…")));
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
                        t(
                            "Профиль удалён. Не удалось обновить список",
                            "Profile deleted. Could not refresh the list.",
                        )
                    } else {
                        t(
                            "Не удалось загрузить профили NetworkManager",
                            "Could not load NetworkManager profiles",
                        )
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
        self.status
            .set_text(t("Удаление профиля…", "Deleting profile…"));
        let weak = Rc::downgrade(self);
        glib::MainContext::default().spawn_local(async move {
            let result = call("ForgetWifi", Some(parameters), 55000).await;
            if let Some(pane) = weak.upgrade() {
                pane.set_busy(false);
                match result {
                    Ok(_) => pane.load(Some(t("Профиль удалён", "Profile deleted"))),
                    Err(error) => {
                        let name = gio::DBusError::remote_error(&error);
                        let detail = match name.as_deref().and_then(|name| name.rsplit('.').next())
                        {
                            Some("PermissionDenied") => t(
                                "NetworkManager запретил удаление",
                                "NetworkManager denied deletion",
                            ),
                            Some("Conflict" | "NoSavedProfile" | "UnknownObject") => t(
                                "Профиль изменился. Обновите список",
                                "Profile changed. Refresh the list.",
                            ),
                            _ => t(
                                "Не удалось подтвердить удаление. Обновите список",
                                "Deletion not confirmed. Refresh the list.",
                            ),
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
