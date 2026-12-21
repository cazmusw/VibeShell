use mosaic_ipc::ApiError;

pub struct Services {
    pub epoch: u64,
    pub stop: std::sync::mpsc::SyncSender<()>,
    pub audio: crate::audio::AudioService,
    pub network: crate::network::NetworkService,
    pub bluetooth: crate::bluetooth::Service,
    pub brightness: crate::brightness::Service,
    pub power: crate::power::Service,
}
#[zbus::interface(name = "org.mosaic.Services1")]
impl Services {
    fn get_snapshot(&self) -> (u64, u64, Vec<String>) {
        (
            self.epoch,
            1,
            vec![
                "health".into(),
                "tray-sni".into(),
                "audio".into(),
                "wifi".into(),
                "bluetooth".into(),
                "brightness".into(),
                "power".into(),
            ],
        )
    }
    fn get_health(&self) -> (&str, bool) {
        (env!("CARGO_PKG_VERSION"), true)
    }
    fn get_audio(&self) -> String {
        self.audio.snapshot()
    }
    async fn get_wifi(&self) -> String {
        toml::to_string(&self.network.snapshot().await).unwrap_or_default()
    }
    async fn get_bluetooth(&self) -> String {
        toml::to_string(&self.bluetooth.snapshot().await).unwrap_or_default()
    }
    async fn get_brightness(&self) -> String {
        toml::to_string(&self.brightness.snapshot().await).unwrap_or_default()
    }
    async fn get_power(&self) -> String {
        toml::to_string(&self.power.snapshot().await).unwrap_or_default()
    }
    async fn set_power_profile(
        &self,
        owner: &str,
        expected: &str,
        target: &str,
    ) -> Result<(), ApiError> {
        self.power.set(owner, expected, target).await
    }
    async fn set_brightness(
        &self,
        owner: &str,
        session: &str,
        device: &str,
        identity: &str,
        max: u32,
        percent: u32,
    ) -> Result<(), ApiError> {
        self.brightness
            .set(owner, session, device, identity, max, percent)
            .await
    }
    async fn set_bluetooth_power(
        &self,
        owner: &str,
        adapter: &str,
        powered: bool,
    ) -> Result<(), ApiError> {
        self.bluetooth.set_power(owner, adapter, powered).await
    }
    async fn scan_bluetooth(&self, owner: &str, adapter: &str) -> Result<(), ApiError> {
        self.bluetooth
            .scan(owner, adapter, crate::bluetooth::ScanTransport::Auto)
            .await
    }
    async fn scan_bluetooth_classic(&self, owner: &str, adapter: &str) -> Result<(), ApiError> {
        self.bluetooth
            .scan(owner, adapter, crate::bluetooth::ScanTransport::Classic)
            .await
    }
    async fn stop_bluetooth_scan(&self, owner: &str, adapter: &str) {
        self.bluetooth.stop_scan(owner, adapter).await;
    }
    async fn change_bluetooth_device(
        &self,
        owner: &str,
        adapter: &str,
        device: &str,
        address: &str,
        action: &str,
    ) -> Result<(), ApiError> {
        let target = crate::bluetooth::DeviceTarget {
            owner,
            adapter,
            path: device,
            address,
        };
        self.bluetooth.change_device(target, action).await
    }
    #[allow(clippy::too_many_arguments)]
    async fn pair_bluetooth(
        &self,
        owner: &str,
        adapter: &str,
        device: &str,
        address: &str,
        token: u64,
        #[zbus(header)] header: zbus::message::Header<'_>,
        #[zbus(connection)] connection: &zbus::Connection,
    ) -> Result<(), ApiError> {
        let target = crate::bluetooth::DeviceTarget {
            owner,
            adapter,
            path: device,
            address,
        };
        self.bluetooth
            .pair(connection, pairing_sender(&header)?, token, target)
            .await
    }
    #[zbus(out_args("prompt", "kind", "code"))]
    fn get_bluetooth_pairing(
        &self,
        token: u64,
        #[zbus(header)] header: zbus::message::Header<'_>,
    ) -> Result<(u64, String, String), ApiError> {
        Ok(self
            .bluetooth
            .pairing_prompt(pairing_sender(&header)?, token))
    }
    fn respond_bluetooth_pairing(
        &self,
        token: u64,
        prompt: u64,
        accept: bool,
        text: &str,
        #[zbus(header)] header: zbus::message::Header<'_>,
    ) -> Result<(), ApiError> {
        self.bluetooth
            .respond_pairing(pairing_sender(&header)?, token, prompt, accept, text)
    }
    fn cancel_bluetooth_pairing(
        &self,
        token: u64,
        #[zbus(header)] header: zbus::message::Header<'_>,
    ) -> Result<(), ApiError> {
        self.bluetooth
            .cancel_pairing(pairing_sender(&header)?, token);
        Ok(())
    }
    async fn get_wifi_profiles(&self) -> Result<String, ApiError> {
        toml::to_string(&self.network.wifi_profiles().await?)
            .map_err(|_| ApiError::Failed("cannot serialize Wi-Fi profiles".into()))
    }
    async fn forget_wifi(
        &self,
        owner: &str,
        path: &str,
        uuid: &str,
        name: &str,
        ssid: &str,
    ) -> Result<(), ApiError> {
        let profile = crate::network::WifiProfile {
            path: path.into(),
            uuid: uuid.into(),
            name: name.into(),
            ssid: ssid.into(),
        };
        self.network.forget_wifi(owner, profile).await
    }
    async fn scan_wifi(&self, adapter: &str) -> Result<(), ApiError> {
        self.network.scan(adapter).await.map(|_| ())
    }
    async fn scan_wifi_with_baseline(&self, adapter: &str) -> Result<i64, ApiError> {
        self.network.scan(adapter).await
    }
    async fn connect_wifi(
        &self,
        adapter: &str,
        ssid: Vec<u8>,
        secured: bool,
    ) -> Result<String, ApiError> {
        self.network.connect_saved(adapter, &ssid, secured).await
    }
    async fn disconnect_wifi(&self, adapter: &str, expected: &str) -> Result<(), ApiError> {
        self.network.disconnect(adapter, expected).await
    }
    async fn join_wifi(
        &self,
        adapter: &str,
        ssid: Vec<u8>,
        mode: &str,
    ) -> Result<String, ApiError> {
        self.network.join_personal(adapter, &ssid, mode).await
    }
    fn set_audio(
        &self,
        revision: u64,
        action: &str,
        device: &str,
        value: u32,
    ) -> Result<(), crate::audio::AudioError> {
        self.audio.apply(revision, action, device, value)
    }
    #[zbus(signal)]
    async fn audio_changed(emitter: &zbus::object_server::SignalEmitter<'_>) -> zbus::Result<()>;
    fn quit(&self) {
        let _ = self.stop.try_send(());
    }
}

fn pairing_sender<'a>(header: &'a zbus::message::Header<'_>) -> Result<&'a str, ApiError> {
    header
        .sender()
        .map(|sender| sender.as_str())
        .ok_or_else(|| {
            ApiError::PermissionDenied("pairing requests require a session bus sender".into())
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use zbus::object_server::Interface;

    #[test]
    fn published_bus_api_can_be_introspected_without_hardware() {
        let (stop, _) = std::sync::mpsc::sync_channel(1);
        let (audio, _unstarted) = crate::audio::AudioService::new(1);
        let service = Services {
            epoch: 1,
            stop,
            audio,
            network: Default::default(),
            bluetooth: Default::default(),
            brightness: Default::default(),
            power: Default::default(),
        };
        let mut xml = String::new();
        service.introspect_to_writer(&mut xml, 0);
        assert!(xml.contains(&format!("interface name=\"{}\"", mosaic_ipc::SERVICES_BUS)));
        for method in [
            "GetSnapshot",
            "GetAudio",
            "SetAudio",
            "GetWifi",
            "ScanWifi",
            "JoinWifi",
            "PairBluetooth",
            "GetBluetooth",
            "SetBrightness",
            "SetPowerProfile",
        ] {
            assert!(
                xml.contains(&format!("method name=\"{method}\"")),
                "missing {method}"
            );
        }
        assert!(xml.contains("signal name=\"AudioChanged\""));
    }
}
