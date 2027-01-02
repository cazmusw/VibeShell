//! Fixed typed requests on one system-bus connection; never accept argv, a
//! file, a channel URL, or any expression. Never automatically repeat Apply.
use gtk::{gio, glib, prelude::*};
use serde_json::Value;
use std::cell::RefCell;
const NAME: &str = "org.mosaic.Updater1";
pub(super) enum Request {
    Summary,
    Prepare(Vec<(String, String)>),
    Apply(String),
    Status(String),
    Cancel(String),
}
impl Request {
    fn wire(&self) -> (&'static str, Option<glib::Variant>) {
        match self {
            Self::Summary => ("GetSummary", None),
            Self::Prepare(p) => ("Prepare", Some((p,).to_variant())),
            Self::Apply(id) => ("Apply", Some((id,).to_variant())),
            Self::Status(id) => ("GetStatus", Some((id,).to_variant())),
            Self::Cancel(id) => ("Cancel", Some((id,).to_variant())),
        }
    }
}
#[derive(Default)]
pub(super) struct Bus(RefCell<Option<gio::DBusConnection>>);
impl Bus {
    pub(super) async fn call(&self, r: Request) -> Result<Value, String> {
        let conn = self.0.borrow().as_ref().filter(|c| !c.is_closed()).cloned();
        let conn = match conn {
            Some(c) => c,
            None => {
                let c = gio::bus_get_future(gio::BusType::System)
                    .await
                    .map_err(|_| "service-unavailable")?;
                self.0.replace(Some(c.clone()));
                c
            }
        };
        let flags = if matches!(r, Request::Apply(_)) {
            gio::DBusCallFlags::ALLOW_INTERACTIVE_AUTHORIZATION
        } else {
            gio::DBusCallFlags::NONE
        };
        let (method, args) = r.wire();
        let result = conn
            .call_future(
                Some(NAME),
                "/org/mosaic/Updater1",
                NAME,
                method,
                args.as_ref(),
                Some(glib::VariantTy::new("(s)").unwrap()),
                flags,
                if method == "Apply" { 120000 } else { 30000 },
            )
            .await
            .map_err(|e| {
                gio::DBusError::remote_error(&e)
                    .map(|s| s.to_string())
                    .unwrap_or("service-unavailable".into())
            })?;
        let (raw,) = result.get::<(String,)>().ok_or("invalid-reply")?;
        super::system_model::accept(&raw)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn protocol_never_sends_json_or_shell_as_request() {
        let (_, p) = Request::Prepare(vec![("install".into(), "vlc".into())]).wire();
        assert_eq!(p.unwrap().type_().as_str(), "(a(ss))");
        let (m, p) = Request::Status("x".into()).wire();
        assert_eq!(m, "GetStatus");
        assert_eq!(p.unwrap().type_().as_str(), "(s)");
        assert!(Request::Summary.wire().1.is_none())
    }
}
