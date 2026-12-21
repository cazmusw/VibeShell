use super::*;

#[derive(PartialEq)]
pub(super) enum VolumeTarget {
    Output(String),
    Input(String),
    Balance(String),
    Stream(u32),
}
impl VolumeTarget {
    pub(super) fn is_current(&self, state: &AudioState) -> bool {
        state.available
            && match self {
                Self::Output(name) => *name == state.default_sink,
                Self::Input(name) => *name == state.default_source,
                Self::Balance(name) => {
                    *name == state.default_sink
                        && state
                            .sinks
                            .iter()
                            .any(|device| device.name == *name && device.balance.is_some())
                }
                Self::Stream(index) => state.playback.iter().any(|stream| stream.index == *index),
            }
    }
}
pub(super) struct VolumeEdit {
    pub(super) target: VolumeTarget,
    timer: glib::SourceId,
}

impl AudioPane {
    pub(super) fn connect_controls(self: &Rc<Self>) {
        for (input, dropdown) in [(false, &self.sink), (true, &self.source)] {
            let weak = Rc::downgrade(self);
            dropdown.connect_selected_notify(move |dropdown| {
                let Some(pane) = weak.upgrade().filter(|p| !p.syncing.get()) else {
                    return;
                };
                let state = pane.state.borrow();
                let devices = if input { &state.sources } else { &state.sinks };
                let Some(device) = devices.get(dropdown.selected() as usize) else {
                    return;
                };
                let name = device.name.clone();
                drop(state);
                pane.apply(
                    if input {
                        "default-source"
                    } else {
                        "default-sink"
                    },
                    name,
                    0,
                );
            });
        }
        for (input, mute) in [(false, &self.sink_mute), (true, &self.source_mute)] {
            let weak = Rc::downgrade(self);
            mute.connect_toggled(move |button| {
                let Some(pane) = weak.upgrade().filter(|p| !p.syncing.get()) else {
                    return;
                };
                let state = pane.state.borrow();
                let name = if input {
                    &state.default_source
                } else {
                    &state.default_sink
                }
                .clone();
                drop(state);
                pane.apply(
                    if input { "source-mute" } else { "sink-mute" },
                    name,
                    u32::from(button.is_active()),
                );
            });
        }
        for (scale, target) in [
            (
                &self.volume,
                VolumeTarget::Output as fn(String) -> VolumeTarget,
            ),
            (&self.input_volume, VolumeTarget::Input),
            (&self.balance, VolumeTarget::Balance),
        ] {
            let weak = Rc::downgrade(self);
            scale.connect_value_changed(move |scale| {
                let Some(pane) = weak
                    .upgrade()
                    .filter(|p| !p.syncing.get() && !p.pending.get())
                else {
                    return;
                };
                let state = pane.state.borrow();
                let target = if *scale == pane.input_volume {
                    target(state.default_source.clone())
                } else {
                    target(state.default_sink.clone())
                };
                drop(state);
                pane.schedule_volume(target, scale.value());
            });
        }
    }

    pub(super) fn schedule_volume(self: &Rc<Self>, target: VolumeTarget, value: f64) {
        let previous = self.cancel_volume();
        let replaced = previous.is_some_and(|previous| previous != target);
        let weak = Rc::downgrade(self);
        // The popup can be dismissed immediately after adjusting the slider.
        let keep_alive = self.quick.then(|| self.clone());
        let timer = glib::timeout_add_local_once(Duration::from_millis(125), move || {
            let Some(pane) = keep_alive.or_else(|| weak.upgrade()) else {
                return;
            };
            let Some(edit) = pane.volume_timer.borrow_mut().take() else {
                return;
            };
            let state = pane.state.borrow();
            let value = value.round() as u32;
            if !edit.target.is_current(&state) {
                drop(state);
                pane.render();
                return;
            }
            let action = match edit.target {
                VolumeTarget::Output(name) => ("sink-volume", name),
                VolumeTarget::Input(name) => ("source-volume", name),
                VolumeTarget::Balance(name) => ("sink-balance", name),
                VolumeTarget::Stream(index) => ("stream-volume", index.to_string()),
            };
            drop(state);
            pane.apply(action.0, action.1, value);
        });
        *self.volume_timer.borrow_mut() = Some(VolumeEdit { target, timer });
        if replaced {
            self.render();
        }
    }

    pub(super) fn cancel_volume(&self) -> Option<VolumeTarget> {
        let edit = self.volume_timer.borrow_mut().take()?;
        edit.timer.remove();
        Some(edit.target)
    }
}
