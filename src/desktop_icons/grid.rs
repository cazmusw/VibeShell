use super::*;

pub(super) fn resize_grid(
    surface: &gdk::Surface,
    view: &gtk::GridView,
    scroller: &gtk::ScrolledWindow,
    entries: &DesktopEntries,
    geometry: &Cell<Option<(i32, i32)>>,
) {
    let size = (surface.width(), surface.height());
    if geometry.replace(Some(size)) == Some(size) {
        return;
    }
    let width = (surface.width() - 2 * INSET).max(0);
    let height = (surface.height() - 2 * INSET).max(0);
    let grid = Grid::new((width / CELL_WIDTH) as u32, (height / CELL_HEIGHT) as u32);
    scroller.set_size_request(CELL_WIDTH * grid.columns as i32, height);
    if entries.grid.replace(grid) != grid {
        view.set_min_columns(1);
        view.set_max_columns(grid.columns);
        view.set_min_columns(grid.columns);
        entries.arrange();
    }
}

pub(super) fn icon_factory(
    menu: &Rc<menu::DesktopMenu>,
    marquee: &Rc<marquee::Marquee>,
) -> gtk::SignalListItemFactory {
    let factory = gtk::SignalListItemFactory::new();
    let menu = menu.clone();
    let marquee = marquee.clone();
    factory.connect_setup(move |_, object| {
        let item = object.downcast_ref::<gtk::ListItem>().expect("list item");
        let tile = gtk::Box::new(gtk::Orientation::Vertical, 4);
        tile.add_css_class("desktop-tile");
        tile.set_valign(gtk::Align::Center);
        let image = gtk::Image::builder().pixel_size(40).build();
        let label = gtk::Label::builder()
            .ellipsize(gtk::pango::EllipsizeMode::End)
            .max_width_chars(20)
            .single_line_mode(true)
            .build();
        tile.append(&image);
        tile.append(&label);
        // Overlay children do not participate in measurement. Icon and label
        // sizes can change without altering the grid's cell geometry.
        let row = gtk::Overlay::new();
        row.set_size_request(CELL_WIDTH, CELL_HEIGHT);
        row.set_overflow(gtk::Overflow::Hidden);
        row.add_overlay(&tile);
        menu.bind_item(&row, item);
        item.set_child(Some(&row));
        marquee.track(item);
    });
    factory.connect_bind(|_, object| {
        let item = object.downcast_ref::<gtk::ListItem>().expect("list item");
        let Some(info) = item.item().and_downcast::<gio::FileInfo>() else {
            return;
        };
        let tile = item
            .child()
            .and_then(|row| row.first_child())
            .expect("tile");
        let filled = file_for_info(&info).is_some();
        item.set_selectable(filled);
        item.set_activatable(filled);
        item.set_focusable(filled);
        tile.set_visible(filled);
        if !filled {
            return;
        }
        let image = tile
            .first_child()
            .and_downcast::<gtk::Image>()
            .expect("icon");
        let label = tile
            .last_child()
            .and_downcast::<gtk::Label>()
            .expect("name");
        if let Some(icon) = info.icon() {
            image.set_from_gicon(&icon);
        } else {
            image.set_icon_name(Some("text-x-generic"));
        }
        let name = info.display_name();
        label.set_label(&name);
        tile.set_tooltip_text(Some(&name));
    });
    factory
}
