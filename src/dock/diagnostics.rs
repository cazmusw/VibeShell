use super::*;

impl Dock {
    pub fn info(&self) -> crate::ipc::DockInfo {
        let m = self.0.model.borrow();
        crate::ipc::DockInfo {
            visible: self.0.config.borrow().enabled && m.visible && self.0.available.get(),
            auto_hide: m.enabled,
            icon_size: self.0.actual_size.get(),
            reduced_motion: self.0.reduced.get(),
            magnification: self.0.config.borrow().magnification,
            animation_active: self.0.tick.borrow().is_some(),
            frames: self.0.frames.get(),
            layout_revision: self.0.layout_revision.get(),
            width: self.0.window.width(),
            height: self.0.window.height(),
            exclusive_zone: self.0.window.exclusive_zone(),
            max_scale: self
                .0
                .buttons
                .borrow()
                .iter()
                .map(|b| b.icon.scale())
                .fold(1., f64::max),
            trigger_mapped: self.0.trigger.is_mapped(),
            trigger_width: self.0.trigger.width(),
            trigger_height: self.0.trigger.height(),
        }
    }
}
