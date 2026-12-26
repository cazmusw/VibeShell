use super::*;

impl Dispatch<force_control::MosaicToplevelControlV1, ()> for State {
    fn event(
        state: &mut Self,
        _: &force_control::MosaicToplevelControlV1,
        event: force_control::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            force_control::Event::ForceCloseDenied { .. } => {
                state.force_denied = true;
                state.publish(true);
            }
            force_control::Event::PreviewIdentifier { cookie, identifier } => {
                // A Wayland object ID can be reused after close. Window IDs never are.
                if !identifier.is_empty()
                    && identifier.len() <= 32
                    && let Some(entry) = state.entries.values_mut().find(|e| e.window.id == cookie)
                {
                    entry.capture_id = Some(identifier);
                    state.publish(true);
                }
            }
        }
    }
}

impl Dispatch<wl_registry::WlRegistry, ()> for State {
    fn event(
        state: &mut Self,
        registry: &wl_registry::WlRegistry,
        event: wl_registry::Event,
        _: &(),
        _: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        if let wl_registry::Event::Global {
            name,
            interface,
            version,
        } = event
        {
            match interface.as_str() {
                "wl_output" => {
                    let output: wl_output::WlOutput = registry.bind(name, version.min(4), qh, ());
                    state.outputs.insert(
                        output.id().protocol_id(),
                        Output {
                            global: name,
                            name: String::new(),
                            mode: None,
                            proxy: output,
                        },
                    );
                }
                "wl_seat" if state.seat.is_none() => {
                    state.seat = Some(registry.bind(name, 1, qh, ()))
                }
                "zwlr_foreign_toplevel_manager_v1" => {
                    state.manager = Some(registry.bind(name, version.min(3), qh, ()))
                }
                "mosaic_toplevel_control_v1" if state.force_control.is_none() => {
                    state.force_control = Some((name, registry.bind(name, version.min(2), qh, ())));
                }
                "mosaic_dock_edge_v1" if state.edge.direct && state.edge.control.is_none() => {
                    state.edge.control = Some((name, registry.bind(name, 1, qh, ())));
                }
                "ext_foreign_toplevel_list_v1" => state.preview.list_global = Some(name),
                "ext_foreign_toplevel_image_capture_source_manager_v1" => {
                    state.preview.source_global = Some(name);
                }
                "ext_image_copy_capture_manager_v1" => state.preview.copy_global = Some(name),
                _ => {}
            }
        } else if let wl_registry::Event::GlobalRemove { name } = event {
            if state
                .force_control
                .as_ref()
                .is_some_and(|(id, _)| *id == name)
                && let Some((_, control)) = state.force_control.take()
            {
                control.destroy();
            }
            if state
                .edge
                .control
                .as_ref()
                .is_some_and(|(id, _)| *id == name)
            {
                state.edge.remove();
            }
            if state.preview.source_global == Some(name) {
                state.preview.source_global = None;
            }
            if state.preview.copy_global == Some(name) {
                state.preview.copy_global = None;
            }
            let removed: Vec<_> = state
                .outputs
                .iter()
                .filter(|(_, o)| o.global == name)
                .map(|(id, _)| *id)
                .collect();
            for id in removed {
                if let Some(o) = state.outputs.remove(&id)
                    && o.proxy.version() >= 3
                {
                    o.proxy.release();
                }
                for e in state.entries.values_mut() {
                    e.outputs.remove(&id);
                }
            }
            state.publish(true);
        }
    }
}
impl Dispatch<wl_output::WlOutput, ()> for State {
    fn event(
        state: &mut Self,
        output: &wl_output::WlOutput,
        event: wl_output::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            wl_output::Event::Name { name } => {
                if let Some(o) = state.outputs.get_mut(&output.id().protocol_id()) {
                    o.name = name.chars().take(256).collect();
                }
                state.publish(true);
            }
            wl_output::Event::Mode {
                flags,
                width,
                height,
                ..
            } => {
                if matches!(flags, wayland_client::WEnum::Value(mode) if mode.contains(wl_output::Mode::Current))
                    && let Some(output) = state.outputs.get_mut(&output.id().protocol_id())
                {
                    output.mode = Some((width, height));
                }
            }
            wl_output::Event::Done => state.publish(true),
            _ => {}
        }
    }
}
impl Dispatch<manager::ZwlrForeignToplevelManagerV1, ()> for State {
    fn event(
        state: &mut Self,
        _: &manager::ZwlrForeignToplevelManagerV1,
        event: manager::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            manager::Event::Toplevel { toplevel } if state.entries.len() < 4096 => {
                let id = state.next;
                state.next = state.next.checked_add(1).expect("window id exhausted");
                state.entries.insert(
                    toplevel.id().protocol_id(),
                    Entry {
                        focus: Default::default(),
                        handle: toplevel,
                        capture_id: None,
                        outputs: HashSet::new(),
                        identity_ready: false,
                        app_id_exact: false,
                        title_exact: false,
                        window: Window {
                            epoch: state.epoch,
                            id,
                            app_id: String::new(),
                            title: String::new(),
                            active: false,
                            minimized: false,
                            fullscreen: false,
                            outputs: Vec::new(),
                        },
                    },
                );
            }
            manager::Event::Finished => {
                state.entries.clear();
                state.publish(false);
            }
            _ => {}
        }
    }
    event_created_child!(State,manager::ZwlrForeignToplevelManagerV1,[0=>(handle::ZwlrForeignToplevelHandleV1,())]);
}
impl Dispatch<handle::ZwlrForeignToplevelHandleV1, ()> for State {
    fn event(
        state: &mut Self,
        handle: &handle::ZwlrForeignToplevelHandleV1,
        event: handle::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let key = handle.id().protocol_id();
        let Some(entry) = state.entries.get_mut(&key) else {
            return;
        };
        match event {
            handle::Event::AppId { app_id } => {
                entry.window.app_id = app_id.chars().take(256).collect();
                entry.app_id_exact = entry.window.app_id.len() == app_id.len();
                entry.identity_ready = false;
            }
            handle::Event::Title { title } => {
                entry.window.title = title.chars().take(512).collect();
                entry.title_exact = entry.window.title.len() == title.len();
                entry.identity_ready = false;
            }
            handle::Event::State { state: flags } => {
                entry.window.fullscreen = flags
                    .chunks_exact(4)
                    .any(|v| u32::from_ne_bytes(v.try_into().unwrap()) == 3);
                entry.window.minimized = flags
                    .chunks_exact(4)
                    .any(|v| u32::from_ne_bytes(v.try_into().unwrap()) == 1);
                entry.window.active = flags
                    .chunks_exact(4)
                    .any(|v| u32::from_ne_bytes(v.try_into().unwrap()) == 2);
            }
            handle::Event::OutputEnter { output } => {
                entry.outputs.insert(output.id().protocol_id());
            }
            handle::Event::OutputLeave { output } => {
                entry.outputs.remove(&output.id().protocol_id());
            }
            handle::Event::Done => {
                // Capture actual entry before the latest-only UI snapshot channel can
                // coalesce a rapid enter/leave. A click request is never an acknowledgement.
                if let Some(app_id) = entry.focus.commit(&entry.window)
                    && let Some(observer) = &state.on_enter
                {
                    observer(app_id);
                }
                entry.identity_ready = true;
                if entry.capture_id.is_none()
                    && state.preview.available()
                    && let Some((_, control)) = &state.force_control
                    && control.version() >= 2
                {
                    control.get_preview_identifier(key, entry.window.id);
                }
                state.publish(true);
            }
            handle::Event::Closed => {
                state.entries.remove(&key);
                handle.destroy();
                state.publish(true);
            }
            _ => {}
        }
    }
}
impl Dispatch<image_list::ExtForeignToplevelListV1, ()> for State {
    fn event(
        state: &mut Self,
        list: &image_list::ExtForeignToplevelListV1,
        event: image_list::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            image_list::Event::Toplevel { toplevel } if state.preview.windows.len() < 4096 => {
                state
                    .preview
                    .windows
                    .insert(toplevel.id().protocol_id(), PreviewWindow::default());
            }
            image_list::Event::Toplevel { toplevel } => toplevel.destroy(),
            image_list::Event::Finished => {
                state.preview.list = None;
                state.preview.windows.clear();
                list.destroy();
            }
            _ => {}
        }
    }
    event_created_child!(State,image_list::ExtForeignToplevelListV1,[0=>(image_handle::ExtForeignToplevelHandleV1,())]);
}
impl Dispatch<image_handle::ExtForeignToplevelHandleV1, ()> for State {
    fn event(
        state: &mut Self,
        handle: &image_handle::ExtForeignToplevelHandleV1,
        event: image_handle::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let key = handle.id().protocol_id();
        let Some(entry) = state.preview.windows.get_mut(&key) else {
            return;
        };
        match event {
            image_handle::Event::AppId { app_id } => {
                entry.app_id = app_id.chars().take(257).collect();
                entry.ready = false;
            }
            image_handle::Event::Title { title } => {
                entry.title = title.chars().take(513).collect();
                entry.ready = false;
            }
            image_handle::Event::Identifier { identifier } if identifier.len() <= 32 => {
                entry.identifier = identifier;
                entry.ready = false;
            }
            image_handle::Event::Done => {
                entry.ready = true;
                state.publish(true);
            }
            image_handle::Event::Closed => {
                state.preview.windows.remove(&key);
                state.publish(true);
                handle.destroy();
            }
            _ => {}
        }
    }
}
delegate_noop!(State:ignore wl_seat::WlSeat);
