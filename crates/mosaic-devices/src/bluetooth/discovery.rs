use super::*;

#[derive(Clone, Copy)]
pub(crate) enum ScanTransport {
    Auto,
    Classic,
}

impl ScanTransport {
    fn bluez_value(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Classic => "bredr",
        }
    }
}

pub(super) type ScanKey = (String, String);
pub(super) type Searches = Arc<Mutex<HashMap<ScanKey, async_channel::Sender<()>>>>;

struct SearchLease {
    searches: Searches,
    key: ScanKey,
    stop: async_channel::Sender<()>,
}

impl Drop for SearchLease {
    fn drop(&mut self) {
        let mut searches = self.searches.lock().unwrap();
        if searches
            .get(&self.key)
            .is_some_and(|stop| stop.same_channel(&self.stop))
        {
            searches.remove(&self.key);
        }
    }
}

impl Service {
    pub(crate) async fn scan(
        &self,
        expected_owner: &str,
        path: &str,
        transport: ScanTransport,
    ) -> Result<(), ApiError> {
        // This connection owns only this scan. Closing it releases the lease even if StopDiscovery fails.
        let bus = system_bus().await.map_err(bluez_error)?;
        let (owner, adapter) = self.adapter(&bus, expected_owner, path).await?;
        if !adapter.powered {
            return Err(ApiError::Conflict("Bluetooth adapter is off".into()));
        }
        let key = (owner.to_string(), path.to_owned());
        let (stop, cancelled) = async_channel::bounded(1);
        {
            let mut searches = self.searches.lock().unwrap();
            match searches.entry(key.clone()) {
                Entry::Vacant(entry) => {
                    entry.insert(stop.clone());
                }
                Entry::Occupied(_) => {
                    return Err(ApiError::Conflict(
                        "Bluetooth search is already running".into(),
                    ));
                }
            }
        }
        let lease = SearchLease {
            searches: self.searches.clone(),
            key,
            stop,
        };
        let proxy = Proxy::new_owned(bus.clone(), owner, path.to_owned(), ADAPTER).await?;
        // BlueZ binds both the filter and discovery to the caller's connection.
        let filter = HashMap::from([("Transport", Value::from(transport.bluez_value()))]);
        proxy
            .call_with_flags::<_, _, ()>(
                "SetDiscoveryFilter",
                MethodFlags::NoAutoStart.into(),
                &(filter,),
            )
            .await
            .map_err(bluez_error)?
            .ok_or(zbus::Error::InvalidReply)?;
        proxy
            .call_with_flags::<_, _, ()>("StartDiscovery", MethodFlags::NoAutoStart.into(), &())
            .await
            .map_err(bluez_error)?
            .ok_or(zbus::Error::InvalidReply)?;
        let executor = bus.executor().clone();
        executor
            .spawn(
                async move {
                    futures_lite::future::race(
                        async {
                            let _ = cancelled.recv().await;
                        },
                        async {
                            async_io::Timer::after(SEARCH_DURATION).await;
                        },
                    )
                    .await;
                    let _ = proxy
                        .call_with_flags::<_, _, ()>(
                            "StopDiscovery",
                            MethodFlags::NoAutoStart.into(),
                            &(),
                        )
                        .await;
                    drop(proxy);
                    let _ = bus.close().await;
                    drop(lease);
                    drop(cancelled);
                },
                "bluetooth discovery",
            )
            .detach();
        Ok(())
    }

    pub(super) fn cancel_scan(&self, owner: &str, path: &str) -> Option<async_channel::Sender<()>> {
        let stop = self
            .searches
            .lock()
            .unwrap()
            .get(&(owner.into(), path.into()))?
            .clone();
        let _ = stop.try_send(());
        Some(stop)
    }

    pub async fn stop_scan(&self, owner: &str, path: &str) {
        if let Some(stop) = self.cancel_scan(owner, path) {
            stop.closed().await;
        }
    }
}
