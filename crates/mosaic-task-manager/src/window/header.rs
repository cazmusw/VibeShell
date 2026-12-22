use gtk::prelude::*;

pub(super) fn install(window: &gtk::ApplicationWindow) -> gtk::SearchEntry {
    let header = gtk::HeaderBar::new();
    header.add_css_class("tasks-head");
    let mark = gtk::DrawingArea::builder()
        .content_width(20)
        .content_height(20)
        .valign(gtk::Align::Center)
        .build();
    mark.set_draw_func(|_, ctx, _, _| {
        ctx.set_source_rgb(0.44, 0.75, 1.);
        for (x, h) in [(1., 7.), (6., 16.), (11., 10.), (16., 13.)] {
            ctx.rectangle(x, 18. - h, 3., h);
        }
        let _ = ctx.fill();
    });
    header.pack_start(&mark);
    header.pack_start(&gtk::Label::new(Some("Диспетчер задач")));
    let search = gtk::SearchEntry::builder()
        .placeholder_text("Поиск по имени, PID или пользователю")
        .width_chars(36)
        .build();
    search.add_css_class("tasks-search");
    header.set_title_widget(Some(&search));
    window.set_titlebar(Some(&header));
    search
}
