pub use mosaic_core::power::*;

#[cfg(feature = "desktop")]
#[path = "power_bus.rs"]
mod bus;
#[cfg(feature = "desktop")]
pub use bus::Service;
