use super::*;
pub(super) fn row(
    title: &str,
    description: Option<&str>,
    widget: &impl IsA<gtk::Widget>,
) -> gtk::Box {
    let row = gtk::Box::new(gtk::Orientation::Horizontal, 12);
    let labels = gtk::Box::new(gtk::Orientation::Vertical, 3);
    labels.set_hexpand(true);
    labels.append(
        &gtk::Label::builder()
            .label(title)
            .xalign(0.)
            .wrap(true)
            .build(),
    );
    if let Some(description) = description {
        let note = gtk::Label::builder()
            .label(description)
            .xalign(0.)
            .wrap(true)
            .build();
        note.add_css_class("dim-label");
        labels.append(&note);
    }
    widget.set_valign(gtk::Align::Center);
    widget
        .upcast_ref::<gtk::Widget>()
        .update_property(&[gtk::accessible::Property::Label(title)]);
    row.append(&labels);
    row.append(widget);
    row
}

pub(super) fn slider(min: f64, max: f64, unit: &'static str) -> gtk::Scale {
    let scale = gtk::Scale::with_range(gtk::Orientation::Horizontal, min, max, 1.);
    scale.set_digits(0);
    scale.set_draw_value(true);
    scale.set_value_pos(gtk::PositionType::Right);
    scale.set_format_value_func(move |_, value| format!("{value:.0} {unit}"));
    scale
}

pub(super) fn slider_row(title: &str, scale: &gtk::Scale) -> gtk::Box {
    let row = gtk::Box::new(gtk::Orientation::Vertical, 4);
    row.append(&gtk::Label::builder().label(title).xalign(0.).build());
    scale.update_property(&[gtk::accessible::Property::Label(title)]);
    row.append(scale);
    row
}
