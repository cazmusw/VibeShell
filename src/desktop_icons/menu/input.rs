use super::*;

impl DesktopMenu {
    pub(in crate::desktop_icons) fn bind_background(self: &Rc<Self>, body: &gtk::Overlay) {
        let click = gtk::GestureClick::new();
        click.set_button(gdk::BUTTON_SECONDARY);
        let menu = self.clone();
        click.connect_pressed(move |click, _, x, y| {
            click.set_state(gtk::EventSequenceState::Claimed);
            menu.show(graphene::Point::new(x as f32, y as f32), None);
        });
        body.add_controller(click);
        let menu = Rc::downgrade(self);
        body.connect_unmap(move |_| {
            if let Some(menu) = menu.upgrade() {
                menu.close_popup();
            }
        });
    }

    pub(in crate::desktop_icons) fn bind_drop(self: &Rc<Self>, body: &gtk::Overlay) {
        let menu = Rc::downgrade(self);
        file_drag::target(
            body,
            true,
            move || {
                let menu = menu.upgrade()?;
                (!menu.busy.get()).then(|| (menu.clone(), menu.entries.directory.clone()))
            },
            |(menu, directory), sources| menu.receive_drop(directory, sources),
        );
    }

    pub(in crate::desktop_icons) fn bind_item(
        self: &Rc<Self>,
        row: &gtk::Overlay,
        item: &gtk::ListItem,
    ) {
        let item_for_drag = item.downgrade();
        let click = gtk::GestureClick::new();
        click.set_button(gdk::BUTTON_SECONDARY);
        let menu = Rc::downgrade(self);
        let item = item.downgrade();
        click.connect_pressed(move |click, _, x, y| {
            let (Some(menu), Some(item), Some(row)) =
                (menu.upgrade(), item.upgrade(), click.widget())
            else {
                return;
            };
            let target = item
                .item()
                .and_downcast::<gio::FileInfo>()
                .and_then(Target::from_info);
            if let (Some(body), Some(target)) = (menu.body.upgrade(), target)
                && let Some(point) =
                    row.compute_point(&body, &graphene::Point::new(x as f32, y as f32))
            {
                click.set_state(gtk::EventSequenceState::Claimed);
                let position = item.position();
                if !menu.entries.selection.is_selected(position) {
                    menu.entries.selection.select_item(position, true);
                }
                menu.show(point, Some(target));
            }
        });
        row.add_controller(click);
        file_drag::source_with_start(
            row,
            {
                let menu = Rc::downgrade(self);
                let source = item_for_drag.clone();
                move || {
                    let (Some(menu), Some(item)) = (menu.upgrade(), source.upgrade()) else {
                        return Vec::new();
                    };
                    if menu.busy.get() {
                        return Vec::new();
                    }
                    if menu.entries.selection.is_selected(item.position()) {
                        menu.selected().map(|target| target.file).collect()
                    } else {
                        item.item()
                            .and_downcast::<gio::FileInfo>()
                            .and_then(|info| file_for_info(&info))
                            .into_iter()
                            .collect()
                    }
                }
            },
            {
                let menu = Rc::downgrade(self);
                let source = item_for_drag.clone();
                move |drag, files| {
                    if let (Some(menu), Some(info)) = (
                        menu.upgrade(),
                        source
                            .upgrade()
                            .and_then(|item| item.item())
                            .and_downcast::<gio::FileInfo>(),
                    ) && let Some(anchor) = file_for_info(&info)
                    {
                        menu.entries.begin_rearrange(drag, &anchor, files);
                    }
                }
            },
        );
        let menu = Rc::downgrade(self);
        file_drag::target(
            row,
            false,
            move || {
                let menu = menu.upgrade()?;
                let item = item_for_drag.upgrade()?;
                let target = item
                    .item()
                    .and_downcast::<gio::FileInfo>()
                    .and_then(Target::from_info)?;
                (target.directory && !menu.busy.get()).then_some((menu, target.file))
            },
            |(menu, directory), sources| menu.receive_drop(directory, sources),
        );
    }
}
