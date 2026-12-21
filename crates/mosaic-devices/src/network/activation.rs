use super::{NM, NetworkService, WifiActivationFailure, WifiSnapshot};
use futures_lite::{StreamExt, future};
use std::{
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use zbus::{Connection, Task};

const ACTIVATION_WATCH: Duration = Duration::from_secs(125);

pub(super) struct ActivationWatch {
    active: String,
    started: Instant,
    reason: Arc<Mutex<Option<u32>>>,
    _task: Task<()>,
}

impl NetworkService {
    pub async fn snapshot(&self) -> WifiSnapshot {
        let Ok(connection) = self.connection().await else {
            return WifiSnapshot::default();
        };
        match self.query(&connection, NM).await {
            Ok(mut snapshot) => {
                let mut watches = self.activations.lock().unwrap();
                watches.retain(|_, watch| watch.started.elapsed() < ACTIVATION_WATCH);
                for adapter in &mut snapshot.adapters {
                    if let Some(watch) = watches.get(&adapter.path)
                        && let Some(reason) = *watch.reason.lock().unwrap()
                    {
                        adapter.activation_failure = Some(WifiActivationFailure {
                            active: watch.active.clone(),
                            reason,
                        });
                    }
                }
                snapshot
            }
            Err(error) => {
                self.activations.lock().unwrap().clear();
                if !matches!(error, zbus::Error::MethodError(..)) {
                    self.connection.lock().unwrap().take();
                }
                WifiSnapshot::default()
            }
        }
    }
}

impl NetworkService {
    pub(super) fn watch_activation(
        &self,
        connection: &Connection,
        path: &str,
        active: &str,
        changes: zbus::proxy::SignalStream<'static>,
    ) {
        let reason = Arc::new(Mutex::new(None));
        let task_reason = reason.clone();
        let task = connection.executor().spawn(
            async move {
                // A failed device state can last less than one snapshot interval.
                let read_changes = async move {
                    let mut changes = changes;
                    while let Some(change) = changes.next().await {
                        let Ok((state, previous, reason)) =
                            change.body().deserialize::<(u32, u32, u32)>()
                        else {
                            continue;
                        };
                        match state {
                            100 => break,
                            120 if (40..=90).contains(&previous) => {
                                *task_reason.lock().unwrap() = Some(reason);
                                break;
                            }
                            _ => (),
                        }
                    }
                };
                future::race(read_changes, async {
                    async_io::Timer::after(ACTIVATION_WATCH).await;
                })
                .await;
            },
            "wifi activation",
        );
        let mut watches = self.activations.lock().unwrap();
        watches.retain(|_, watch| watch.started.elapsed() < ACTIVATION_WATCH);
        watches.insert(
            path.to_owned(),
            ActivationWatch {
                active: active.to_owned(),
                started: Instant::now(),
                reason,
                _task: task,
            },
        );
    }
}
