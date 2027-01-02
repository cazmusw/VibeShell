//! Private per-user recovery hints, never authorization or installation facts.
use super::system_model::{action, id, Queue};
use mosaic_updater_storage::journal::{Area, Journal, Slot};
use serde_json::{json, Value};
use std::path::Path;
#[derive(Clone, Debug, Default)]
pub(crate) struct Pending {
    pub queue: Queue,
    pub active: Option<String>,
}
impl Pending {
    fn open(create: bool) -> Result<Journal, std::io::Error> {
        let home = crate::model::state_home().map_err(std::io::Error::other)?;
        // Dedicated namespace. /etc is only a stable identity for this system client;
        // Journal opens it read-only and refuses all state directories beneath it.
        Journal::open(
            Path::new("/etc"),
            &home.join("mosaic-updater1-client"),
            Area::Drafts,
            create,
        )
    }
    pub(crate) fn load() -> Result<Self, String> {
        let journal = match Self::open(false) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Self::default()),
            x => x.map_err(|e| e.to_string())?,
        };
        let Some(bytes) = journal.read(Slot::Current).map_err(|e| e.to_string())? else {
            return Ok(Self::default());
        };
        Self::decode(&bytes)
    }
    fn decode(bytes: &[u8]) -> Result<Self, String> {
        let v: Value = serde_json::from_slice(bytes).map_err(|_| "invalid-client-state")?;
        let o = v["queue"]
            .as_object()
            .filter(|o| o.len() <= 256)
            .ok_or("invalid-client-state")?;
        if v["version"] != 1 || !v["active"].is_null() && !v["active"].as_str().is_some_and(id) {
            return Err("invalid-client-state".into());
        }
        let mut queue = Queue::new();
        for (k, v) in o {
            let a = v
                .as_str()
                .filter(|a| action(a))
                .ok_or("invalid-client-state")?;
            if !id(k) {
                return Err("invalid-client-state".into());
            }
            queue.insert(k.clone(), a.into());
        }
        Ok(Self {
            queue,
            active: v["active"].as_str().map(str::to_owned),
        })
    }
    pub(crate) fn save(&self) -> Result<(), String> {
        Self::open(true)
            .and_then(|j| {
                j.write(
                    Slot::Current,
                    json!({"version":1,"queue":self.queue,"active":self.active})
                        .to_string()
                        .as_bytes(),
                )
            })
            .map_err(|e| e.to_string())
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_recovered_plan_is_only_an_id() {
        let p = Pending::decode(
            br#"{"version":1,"queue":{"vlc":"install"},"active":"a","approved":true}"#,
        )
        .unwrap();
        assert_eq!(p.active.as_deref(), Some("a"));
        assert_eq!(p.queue.get("vlc").unwrap(), "install");
    }
    #[test]
    fn malformed_queue_cannot_be_sent() {
        assert!(
            Pending::decode(br#"{"version":1,"queue":{"x":"execute"},"active":null}"#).is_err()
        );
    }
}
