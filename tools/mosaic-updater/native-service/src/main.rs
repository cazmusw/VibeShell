use mosaic_updater_service::{
    bus::{Service, NAME, PATH},
    host::Machine,
    Broker,
};
fn main() -> Result<(), Box<dyn std::error::Error>> {
    if unsafe { libc::geteuid() } != 0 {
        return Err("requires system service account".into());
    }
    futures_lite::future::block_on(async {
        let b = Broker::open(std::path::Path::new("/var/lib/mosaic-updater"), 0)?;
        let service = Service::new(b, Machine::default());
        let _c = zbus::connection::Builder::address("unix:path=/run/dbus/system_bus_socket")?
            .serve_at(PATH, service)?
            .name(NAME)?
            .build()
            .await?;
        std::future::pending::<()>().await;
        Ok(())
    })
}
