pub use mosaic_core::settings::*;
pub use mosaic_platform::config::{load, recover, save};
#[cfg(feature = "desktop")]
pub mod desktop_profile;
