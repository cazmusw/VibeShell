//! Test-only executable; never packaged. Refuses root and does not use a system bus.
use mosaic_updater_service::{
    bus::{Service, NAME, PATH},
    host::Machine,
    Broker,
};
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let uid = unsafe { libc::geteuid() };
    if uid == 0 {
        return Err("non-root test only".into());
    }
    let t = tempfile::tempdir()?;
    let s = Service::new(Broker::open(t.path(), uid)?, Machine::default());
    futures_lite::future::block_on(async {
        let _c = zbus::connection::Builder::session()?
            .serve_at(PATH, s)?
            .name(NAME)?
            .build()
            .await?;
        std::future::pending::<()>().await;
        Ok(())
    })
}
