use super::{Connection, Dispatch, Proxy, QueueHandle, State, Tracker, edge_protocol, glib};
use edge_protocol::mosaic_dock_edge_v1 as edge;

use super::edge_delivery::{EdgeDelivery, EdgeEvent};

#[derive(Default)]
pub(super) struct EdgeWatch {
    pub(super) direct: bool,
    pub(super) control: Option<(u32, edge::MosaicDockEdgeV1)>,
    next: u32,
    active: Option<EdgeDelivery>,
}

impl EdgeWatch {
    pub(super) fn new(direct: bool) -> Self {
        Self {
            direct,
            ..Self::default()
        }
    }

    fn finish(&mut self) {
        if let Some(active) = self.active.take() {
            glib::idle_add_local_once(active.finish());
        }
    }

    pub(super) fn remove(&mut self) {
        self.finish();
        if let Some((_, control)) = self.control.take() {
            control.destroy();
        }
    }
}

impl Tracker {
    pub(crate) fn bottom_edge_supported(&self) -> bool {
        self.state.edge.control.is_some()
    }

    /// The caller supplies only the clipped projection of its currently targeted
    /// app in dock-surface logical coordinates. A stock compositor returns None.
    pub(crate) fn arm_bottom_edge(
        &mut self,
        left: i32,
        right: i32,
        notify: EdgeEvent,
    ) -> Option<u32> {
        if left < 0 || !(1..=160).contains(&right.checked_sub(left)?) {
            return None;
        }
        let edge = &mut self.state.edge;
        let (_, control) = edge.control.clone()?;
        let generation = edge.next.checked_add(1)?;
        edge.finish();
        edge.next = generation;
        edge.active = Some(EdgeDelivery::new(generation, notify));
        control.arm(generation, left, right);
        if self.connection.flush().is_err() {
            edge.remove();
            let _ = self.connection.flush();
            return None;
        }
        Some(generation)
    }

    pub(crate) fn cancel_bottom_edge(&mut self, generation: u32) {
        let edge = &mut self.state.edge;
        if edge
            .active
            .as_ref()
            .is_some_and(|active| active.generation == generation)
        {
            edge.finish();
            if let Some((_, control)) = &edge.control {
                control.cancel(generation);
                if self.connection.flush().is_err() {
                    edge.remove();
                    let _ = self.connection.flush();
                }
            }
        }
    }
}

impl Dispatch<edge::MosaicDockEdgeV1, ()> for State {
    fn event(
        state: &mut Self,
        proxy: &edge::MosaicDockEdgeV1,
        event: edge::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let edge = &mut state.edge;
        let Some(active) = edge.active.as_mut() else {
            return;
        };
        if !edge
            .control
            .as_ref()
            .is_some_and(|(_, current)| current.id() == proxy.id())
        {
            return;
        }
        match event {
            edge::Event::Held { generation: n } if n == active.generation => {
                if let Some(callback) = active.held() {
                    glib::idle_add_local_once(callback);
                }
            }
            edge::Event::Finished { generation: n } if n == active.generation => edge.finish(),
            _ => {}
        }
    }
}
