//! The bus names the sender. A UID, URL, path, command, plan document or grant
//! supplied by the UI is never an authorization credential.
use crate::{validate, Broker, Caller, Proposal, Record, Snapshot, R};
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    sync::Arc,
    time::{SystemTime, UNIX_EPOCH},
};
use zbus::{
    message::{Flags, Header},
    zvariant::Value as Variant,
    Connection,
};
pub const NAME: &str = "org.mosaic.Updater1";
pub const PATH: &str = "/org/mosaic/Updater1";
pub const AUTH_ACTION: &str = "org.mosaic.updater.apply";
pub fn failure(code: &str) -> String {
    json!({"formatVersion":1,"ok":false,"code":code}).to_string()
}
pub fn progress(r: &Record) -> Value {
    json!({"formatVersion":1,"ok":true,"planId":r.id,"state":r.state,"canCancel":r.state.can_cancel()})
}
pub fn preview(r: &Record) -> Value {
    json!({"formatVersion":1,"ok":true,"planId":r.id,"state":r.state,"initiator":r.owner.uid,"expiresAt":r.expires,"baseGeneration":r.plan.before.generation,"inputHashes":r.plan.before.hashes,"resultHashes":r.plan.after.hashes,"changes":r.plan.changes,"affectedPackages":r.plan.affected})
}
fn now() -> R<u64> {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .map_err(|_| "clock-error")
}
async fn caller(c: &Connection, h: &Header<'_>) -> R<Caller> {
    let sender = h.sender().ok_or("caller-unavailable")?;
    let proxy = zbus::fdo::DBusProxy::new(c)
        .await
        .map_err(|_| "caller-unavailable")?;
    let uid = proxy
        .get_connection_unix_user(sender.clone().into())
        .await
        .map_err(|_| "caller-disconnected")?;
    Ok(Caller {
        uid,
        unique: sender.to_string(),
        bus: c.server_guid().to_string(),
    })
}
async fn grant(c: &Connection, h: &Header<'_>, p: &Record) -> R<()> {
    let name = h.sender().ok_or("caller-unavailable")?.as_str();
    let subject = (
        "system-bus-name",
        HashMap::from([("name", Variant::from(name))]),
    );
    let details = HashMap::from([
        ("mosaic.plan_id", p.id.as_str()),
        ("mosaic.base_generation", p.plan.before.generation.as_str()),
    ]);
    let flags = if h.primary().flags().contains(Flags::AllowInteractiveAuth) {
        1u32
    } else {
        0u32
    };
    let reply = c
        .call_method(
            Some("org.freedesktop.PolicyKit1"),
            "/org/freedesktop/PolicyKit1/Authority",
            Some("org.freedesktop.PolicyKit1.Authority"),
            "CheckAuthorization",
            &(subject, AUTH_ACTION, details, flags, ""),
        )
        .await
        .map_err(|_| "authorization-unavailable")?;
    polkit_granted(&reply)
}
pub fn polkit_granted(reply: &zbus::Message) -> R<()> {
    type Reply = (bool, bool, HashMap<String, String>);
    let ((authorized, challenge, _),): (Reply,) = reply
        .body()
        .deserialize()
        .map_err(|_| "authorization-unavailable")?;
    if authorized && !challenge {
        Ok(())
    } else {
        Err("not-authorized")
    }
}
/// Only the daemon constructs this backend. Private UI input is not a backend.
pub trait Backend: Send + Sync + 'static {
    fn summary(&self) -> R<Value>;
    fn recovery_observation(&self) -> Value {
        json!({"administratorAction":"inspect-journal-and-retained-files"})
    }

    fn proposal(&self, actions: &[(String, String)]) -> R<Proposal>;
    fn current(&self) -> R<Snapshot>;
    fn can_apply(&self) -> bool;
    fn start(&self, broker: Arc<Broker>, record: Record) -> R<()>;
}
pub struct Service {
    broker: Arc<Broker>,
    backend: Arc<dyn Backend>,
}
impl Service {
    pub fn new(broker: Broker, backend: impl Backend) -> Self {
        Self {
            broker: Arc::new(broker),
            backend: Arc::new(backend),
        }
    }
}
#[zbus::interface(name = "org.mosaic.Updater1")]
impl Service {
    async fn get_summary(&self) -> String {
        if self.broker.blocked() {
            return json!({"formatVersion":1,"ok":true,"available":false,"state":"recovery-required","canApply":false,"code":"recovery-required","cards":[],"recovery":self.backend.recovery_observation()}).to_string();
        }
        match self.backend.summary(){Ok(mut s)if s.is_object()=>{s["formatVersion"]=json!(1);s["ok"]=json!(true);s.to_string()},Ok(_)=>failure("invalid-backend-response"),Err(code)=>json!({"formatVersion":1,"ok":true,"available":false,"state":"unavailable","canApply":false,"code":code,"cards":[]}).to_string()}
    }
    async fn prepare(
        &self,
        actions: Vec<(String, String)>,
        #[zbus(connection)] c: &Connection,
        #[zbus(header)] h: Header<'_>,
    ) -> String {
        let r = async {
            validate(&actions)?;
            let owner = caller(c, &h).await?;
            let p = self.backend.proposal(&actions)?;
            self.broker.prepare(owner, p, now()?)
        }
        .await;
        r.map(|p| preview(&p).to_string()).unwrap_or_else(failure)
    }
    async fn get_status(
        &self,
        id: &str,
        #[zbus(connection)] c: &Connection,
        #[zbus(header)] h: Header<'_>,
    ) -> String {
        let r = async {
            let who = caller(c, &h).await?;
            let row = self.broker.status(&who, id)?;
            let disconnected = if row.state != crate::Stage::Prepared || row.owner == who {
                false
            } else if row.owner.bus != who.bus {
                true
            } else {
                let proxy = zbus::fdo::DBusProxy::new(c)
                    .await
                    .map_err(|_| "caller-unavailable")?;
                !proxy
                    .name_has_owner(
                        zbus::names::BusName::try_from(row.owner.unique.as_str())
                            .map_err(|_| "corrupt-journal")?,
                    )
                    .await
                    .map_err(|_| "caller-unavailable")?
            };
            self.broker
                .reconcile_preview(&who, id, now()?, disconnected)
        }
        .await;
        r.map(|p| progress(&p).to_string()).unwrap_or_else(failure)
    }
    async fn cancel(
        &self,
        id: &str,
        #[zbus(connection)] c: &Connection,
        #[zbus(header)] h: Header<'_>,
    ) -> String {
        let r = async {
            let who = caller(c, &h).await?;
            self.broker.cancel(&who, id)
        }
        .await;
        r.map(|p| progress(&p).to_string()).unwrap_or_else(failure)
    }
    async fn apply(
        &self,
        id: &str,
        #[zbus(connection)] c: &Connection,
        #[zbus(header)] h: Header<'_>,
    ) -> String {
        let r = async {
            let who = caller(c, &h).await?;
            let p = self.broker.status(&who, id)?;
            if p.owner != who {
                return Err("not-plan-owner");
            }
            if p.state != crate::Stage::Prepared {
                return Err("already-started");
            }
            if now()? < p.created || now()? >= p.expires {
                return Err("expired");
            }
            if !self.backend.can_apply() {
                return Err("protected-policy-unavailable");
            }
            if self.backend.current()? != p.plan.before {
                return Err("changed-inputs");
            }
            grant(c, &h, &p).await?;
            if caller(c, &h).await? != who {
                return Err("caller-disconnected");
            }
            let current = self.backend.current()?;
            let record = self.broker.begin(&who, id, &current, now()?, true)?;
            if let Err(e) = self.backend.start(self.broker.clone(), record) {
                self.broker.build_failed(id)?;
                return Err(e);
            }
            self.broker.status(&who, id)
        }
        .await;
        r.map(|p| progress(&p).to_string()).unwrap_or_else(failure)
    }
}
