use crate::{
    display_values::{mem, pct, rate},
    menu,
    processes::Process,
};
use gtk::{glib, pango, prelude::*};

pub(super) fn install(view: &gtk::ColumnView) {
    let name = text_column("Процесс", 0, |p| p.name.clone(), |a, b| a.name.cmp(&b.name));
    view.append_column(&name);
    view.append_column(&text_column(
        "PID",
        82,
        |p| p.identity.pid.to_string(),
        |a, b| a.identity.pid.cmp(&b.identity.pid),
    ));
    view.append_column(&text_column(
        "Состояние",
        -122,
        |p| p.state.into(),
        |a, b| a.state.cmp(b.state),
    ));
    let cpu = text_column("ЦП", 90, |p| pct(p.cpu), |a, b| a.cpu.cmp(&b.cpu));
    view.append_column(&cpu);
    view.append_column(&text_column(
        "Память",
        124,
        |p| mem(p.rss_kib),
        |a, b| a.rss_kib.cmp(&b.rss_kib),
    ));
    view.append_column(&text_column(
        "Диск",
        118,
        |p| p.disk.map(rate).unwrap_or_else(|| "—".into()),
        |a, b| a.disk.cmp(&b.disk),
    ));
    view.append_column(&text_column(
        "Потоки",
        94,
        |p| p.threads.to_string(),
        |a, b| a.threads.cmp(&b.threads),
    ));
    view.append_column(&text_column(
        "Пользователь",
        -158,
        |p| p.user.clone(),
        |a, b| a.user.cmp(&b.user),
    ));
    view.sort_by_column(Some(&cpu), gtk::SortType::Descending);
}

fn text_column(
    title: &'static str,
    width: i32,
    text: impl Fn(&Process) -> String + 'static,
    compare: fn(&Process, &Process) -> std::cmp::Ordering,
) -> gtk::ColumnViewColumn {
    let factory = gtk::SignalListItemFactory::new();
    factory.connect_setup(move |_, item| {
        let item = item
            .downcast_ref::<gtk::ListItem>()
            .expect("column list item");
        let label = gtk::Label::builder()
            .xalign(if width > 0 { 1. } else { 0. })
            .ellipsize(pango::EllipsizeMode::End)
            .margin_top(3)
            .margin_bottom(3)
            .margin_start(5)
            .margin_end(5)
            .build();
        menu::install(&label, item);
        item.set_child(Some(&label));
    });
    factory.connect_bind(move |_, item| {
        let item = item
            .downcast_ref::<gtk::ListItem>()
            .expect("column list item");
        let label = item
            .child()
            .and_downcast::<gtk::Label>()
            .expect("column label");
        let object = item
            .item()
            .and_downcast::<glib::BoxedAnyObject>()
            .expect("process row");
        let process = object.borrow::<Process>();
        let value = text(&process);
        label.set_text(&value);
        label.set_tooltip_text(Some(&value));
        if title == "ЦП" && process.cpu.unwrap_or_default() >= 30 {
            label.add_css_class("busy");
        } else {
            label.remove_css_class("busy");
        }
    });
    let col = gtk::ColumnViewColumn::new(Some(title), Some(factory));
    if width == 0 {
        col.set_expand(true);
    } else {
        col.set_fixed_width(width.abs());
    }
    col.set_resizable(true);
    col.set_sorter(Some(&gtk::CustomSorter::new(move |a, b| {
        let a = a.downcast_ref::<glib::BoxedAnyObject>().unwrap();
        let b = b.downcast_ref::<glib::BoxedAnyObject>().unwrap();
        compare(&a.borrow(), &b.borrow()).into()
    })));
    col
}
