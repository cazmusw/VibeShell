use super::{AgentState, Attempt, agent::Agent};
use super::super::{DeviceTarget, Service, bluez_error};
use futures_lite::{StreamExt, future};
use mosaic_ipc::ApiError;
use std::{
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
use zbus::{Connection, Proxy, fdo::DBusProxy, proxy::MethodFlags, zvariant::ObjectPath};

const AGENT_PATH: &str = "/org/mosaic/BluetoothPairingAgent";
const PAIR_TIMEOUT: Duration = Duration::from_secs(85);

struct PairingSlot<'a>(&'a Mutex<Option<Arc<Attempt>>>);
impl Drop for PairingSlot<'_> {
    fn drop(&mut self) {
        if let Some(attempt) = self.0.lock().unwrap().take() {
            attempt.cancel.close();
            attempt.clear_prompt();
        }
    }
}

impl Service {
    pub async fn pair(
        &self,
        session: &Connection,
        requester: &str,
        token: u64,
        target: DeviceTarget<'_>,
    ) -> Result<(), ApiError> {
        if !self.pairing_enabled {
            return Err(ApiError::PermissionDenied(
                "Mosaic Bluetooth pairing agent is disabled".into(),
            ));
        }
        if token == 0 {
            return Err(ApiError::InvalidArgument("invalid pairing token".into()));
        }
        let (cancel, cancelled) = async_channel::bounded(1);
        let attempt = Arc::new(Attempt {
            token,
            requester: requester.into(),
            daemon: target.owner.into(),
            target: target.path.into(),
            state: Mutex::new(AgentState::default()),
            cancel,
            active: AtomicBool::new(false),
        });
        {
            let mut slot = self.pairing.lock().unwrap();
            if slot.is_some() {
                return Err(ApiError::Conflict(
                    "Bluetooth pairing is already in progress".into(),
                ));
            }
            *slot = Some(attempt.clone());
        }
        let _slot = PairingSlot(&self.pairing);
        let _operation = self.lock_device(&target)?;
        let system = self.bus().await?;
        let (_, adapter, device) = self.device_target(&system, &target).await?;
        if !adapter.powered || device.paired {
            return Err(ApiError::Conflict(
                "Bluetooth device cannot be paired in its current state".into(),
            ));
        }

        let broker = DBusProxy::new(session).await?;
        let mut owners = broker
            .receive_name_owner_changed_with_args(&[(0, requester)])
            .await?;
        if !broker
            .name_has_owner(requester.try_into().map_err(zbus::Error::from)?)
            .await
            .map_err(zbus::Error::from)?
        {
            return Err(cancelled_error());
        }

        let bus = zbus::connection::Builder::system()?
            .method_timeout(PAIR_TIMEOUT)
            .serve_at(AGENT_PATH, Agent(attempt.clone()))?
            .build()
            .await?;
        let registration =
            Proxy::new(&bus, target.owner, "/org/bluez", "org.bluez.AgentManager1").await?;
        let peer = Proxy::new(&bus, target.owner, target.path, super::DEVICE).await?;
        let agent_path = ObjectPath::try_from(AGENT_PATH).map_err(zbus::Error::from)?;
        let work = async {
            let setup = bounded(registration.call_with_flags::<_, _, ()>(
                "RegisterAgent",
                MethodFlags::NoAutoStart.into(),
                &(&agent_path, "KeyboardDisplay"),
            ))
            .await;
            if let Err(error) = setup {
                return (Err(error), false);
            }
            if attempt.cancel.is_closed() {
                return (Err(cancelled_error()), false);
            }
            // Pair and registration deliberately use the same unique connection.
            attempt.active.store(true, Ordering::Release);
            let reply = peer
                .call_with_flags::<_, _, ()>("Pair", MethodFlags::NoAutoStart.into(), &())
                .await
                .map_err(bluez_error)
                .and_then(|value| value.ok_or(zbus::Error::InvalidReply.into()));
            (reply, true)
        };
        let stop = async {
            future::race(
                async {
                    let _ = cancelled.recv().await;
                },
                async {
                    let _ = owners.next().await;
                },
            )
            .await;
            (Err(cancelled_error()), false)
        };
        let (result, completed) = future::or(future::or(work, stop), async {
            async_io::Timer::after(PAIR_TIMEOUT).await;
            (
                Err(ApiError::Timeout("Bluetooth pairing timed out".into())),
                false,
            )
        })
        .await;
        attempt.cancel.close();
        attempt.clear_prompt();
        if completed {
            let _ = bounded(registration.call_with_flags::<_, _, ()>(
                "UnregisterAgent",
                MethodFlags::NoAutoStart.into(),
                &(&agent_path,),
            ))
            .await;
        }
        drop(peer);
        drop(registration);
        // BlueZ cancels pairing associated with a disconnected requester. Closing
        // this dedicated connection never cancels another client's request.
        let _ = bus.close().await;
        result
    }
}

async fn bounded(
    request: impl std::future::Future<Output = zbus::Result<Option<()>>>,
) -> Result<(), ApiError> {
    future::race(
        async {
            request
                .await
                .map_err(bluez_error)?
                .ok_or(zbus::Error::InvalidReply.into())
        },
        async {
            async_io::Timer::after(Duration::from_secs(3)).await;
            Err(ApiError::Timeout(
                "Bluetooth pairing agent did not respond".into(),
            ))
        },
    )
    .await
}

fn cancelled_error() -> ApiError {
    ApiError::Cancelled("Bluetooth pairing cancelled".into())
}
