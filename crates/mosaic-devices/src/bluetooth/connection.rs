use super::*;

impl Service {
    pub(super) fn lock_device(
        &self,
        target: &DeviceTarget<'_>,
    ) -> Result<DeviceLock<'_>, ApiError> {
        if target.path.len() > 192 || target.owner.len() > 255 || target.address.is_empty() {
            return Err(ApiError::InvalidArgument(
                "invalid Bluetooth device identity".into(),
            ));
        }
        let key = (target.owner.into(), target.path.into());
        if !self.devices.lock().unwrap().insert(key.clone()) {
            return Err(ApiError::Conflict(
                "operation already pending on this Bluetooth device".into(),
            ));
        }
        Ok(DeviceLock {
            devices: &self.devices,
            key,
        })
    }

    pub(super) async fn device_target(
        &self,
        bus: &Connection,
        target: &DeviceTarget<'_>,
    ) -> Result<(OwnedUniqueName, Adapter, Device), ApiError> {
        let (owner, adapter) = self.adapter(bus, target.owner, target.adapter).await?;
        let device = adapter
            .devices
            .iter()
            .find(|device| device.path == target.path && device.address == target.address)
            .cloned()
            .ok_or_else(|| ApiError::Conflict("Bluetooth device changed".into()))?;
        Ok((owner, adapter, device))
    }

    pub async fn change_device(
        &self,
        target: DeviceTarget<'_>,
        action: &str,
    ) -> Result<(), ApiError> {
        if !matches!(action, "connect" | "disconnect" | "remove") {
            return Err(ApiError::InvalidArgument(
                "unknown Bluetooth device action".into(),
            ));
        }
        let _lock = self.lock_device(&target)?;
        let state_bus = self.bus().await?;
        let (owner, adapter, device) = self.device_target(&state_bus, &target).await?;
        let bus = zbus::connection::Builder::system()?
            .method_timeout(Duration::from_secs(30))
            .build()
            .await?;
        let flags = MethodFlags::NoAutoStart.into();
        let reply = if action == "remove" {
            if !device.paired && !device.connected {
                return Err(ApiError::Conflict(
                    "Bluetooth device has no saved pairing".into(),
                ));
            }
            let path = ObjectPath::try_from(device.path.as_str()).map_err(zbus::Error::from)?;
            Proxy::new(&bus, owner.as_str(), target.adapter, ADAPTER)
                .await?
                .call_with_flags::<_, _, ()>("RemoveDevice", flags, &(path,))
                .await
        } else {
            if !adapter.powered || (action == "connect" && !device.paired) {
                return Err(ApiError::Conflict("Bluetooth device state changed".into()));
            }
            let connect = action == "connect";
            if device.connected == connect {
                return Ok(());
            }
            let method = if connect { "Connect" } else { "Disconnect" };
            let reply = Proxy::new(&bus, owner.as_str(), device.path.as_str(), DEVICE)
                .await?
                .call_with_flags::<_, _, ()>(method, flags, &())
                .await;
            if connect
                && matches!(&reply, Err(zbus::Error::MethodError(name, _, _))
                    if matches!(name.as_str(),
                        "org.bluez.Error.InProgress" | "org.bluez.Error.AlreadyConnected"))
            {
                return self.wait_for_connection(&state_bus, &target).await;
            }
            reply
        };
        reply
            .map_err(bluez_error)?
            .ok_or_else(|| zbus::Error::InvalidReply.into())
    }

    pub(super) async fn wait_for_connection(
        &self,
        state_bus: &Connection,
        target: &DeviceTarget<'_>,
    ) -> Result<(), ApiError> {
        future::race(
            async {
                loop {
                    let (_, adapter, device) = self.device_target(state_bus, target).await?;
                    if !adapter.powered || !device.paired {
                        return Err(ApiError::Conflict("Bluetooth device state changed".into()));
                    }
                    if device.connected {
                        return Ok(());
                    }
                    async_io::Timer::after(Duration::from_millis(200)).await;
                }
            },
            async {
                async_io::Timer::after(Duration::from_secs(6)).await;
                Err(ApiError::Timeout(
                    "Bluetooth device still did not connect".into(),
                ))
            },
        )
        .await
    }
}
