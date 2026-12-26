mod edge_lens;
pub use edge_lens::fit_viewport_lens;
mod layout;
mod motion;
mod visibility;
mod window_state;

pub use layout::{divider_index, fitting_icon_size, pin_before_at, reorder, visual_icon_size};
pub use motion::{HoverFrame, HoverMotion, LensSlot, dock_lens, ease, zoom, zoom_with};
pub use visibility::{AutoHide, Event};
pub use window_state::{Launches, WindowIndicator};
