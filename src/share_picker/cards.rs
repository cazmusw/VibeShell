use super::*;

pub(super) struct Cards {
    pub(super) flow: gtk::FlowBox,
    pub(super) cards: Vec<Card>,
}

pub(super) struct Card {
    pub(super) source: Source,
    tile: gtk::FlowBoxChild,
    pub(super) picture: gtk::Picture,
    details: gtk::Label,
    resolution: gtk::Label,
}

impl Card {
    pub(super) fn is_sensitive(&self) -> bool {
        self.tile.is_sensitive()
    }
}

impl Cards {
    pub(super) fn update(&self, live: &LiveSources) {
        for card in &self.cards {
            let available = live.contains(&card.source.capture);
            card.tile.set_sensitive(available);
            if !available {
                if card.tile.is_selected() {
                    self.flow.unselect_child(&card.tile);
                }
                card.picture.set_paintable(gdk::Paintable::NONE);
            }
            let (details, resolution) = match &card.source.capture {
                Capture::Monitor(name) => (
                    card.source.detail.as_str(),
                    live.screens.get(name).copied().flatten(),
                ),
                Capture::Window(id) => (live.windows.get(id).map_or("", String::as_str), None),
            };
            if card.details.text() != details {
                card.details.set_tooltip_text(Some(details));
                card.details.set_text(details);
            }
            card.resolution.set_visible(resolution.is_some());
            if let Some((width, height)) = resolution {
                card.resolution.set_text(&format!("{width} × {height}"));
            }
        }
    }
}

pub(super) fn make_cards(sources: &[Source], live: &LiveSources, windows: bool) -> Cards {
    let flow = gtk::FlowBox::builder()
        .selection_mode(gtk::SelectionMode::Single)
        .activate_on_single_click(false)
        .homogeneous(true)
        .max_children_per_line(3)
        .row_spacing(10)
        .column_spacing(10)
        .valign(gtk::Align::Start)
        .build();
    let mut cards = Vec::new();
    for source in sources
        .iter()
        .filter(|source| matches!(source.capture, Capture::Window(_)) == windows)
    {
        let picture = gtk::Picture::builder()
            .content_fit(gtk::ContentFit::Contain)
            .can_shrink(true)
            .hexpand(true)
            .build();
        let preview = gtk::Overlay::builder()
            .width_request(190)
            .height_request(110)
            .css_classes(["share-preview"])
            .build();
        preview.set_child(Some(&gtk::Image::from_icon_name(if windows {
            "window-new-symbolic"
        } else {
            "video-display-symbolic"
        })));
        preview.add_overlay(&picture);

        let title = card_label(if source.title.is_empty() {
            translate("Untitled window")
        } else {
            &source.title
        });
        title.add_css_class("share-title");
        let check = gtk::Image::from_icon_name("object-select-symbolic");
        check.add_css_class("share-check");
        let heading = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        heading.append(&title);
        heading.append(&check);
        let details = card_label("");
        details.add_css_class("share-muted");
        let resolution = card_label("");
        resolution.add_css_class("share-muted");

        let tile = gtk::FlowBoxChild::new();
        tile.add_css_class("share-card");
        let contents = gtk::Box::new(gtk::Orientation::Vertical, 5);
        contents.append(&preview);
        contents.append(&heading);
        contents.append(&details);
        contents.append(&resolution);
        tile.set_tooltip_text(Some(title.text().as_str()));
        tile.set_child(Some(&contents));
        flow.append(&tile);
        cards.push(Card {
            source: source.clone(),
            tile,
            picture,
            details,
            resolution,
        });
    }
    let cards = Cards { flow, cards };
    cards.update(live);
    cards
}

fn card_label(text: &str) -> gtk::Label {
    gtk::Label::builder()
        .label(text)
        .xalign(0.0)
        .hexpand(true)
        .ellipsize(pango::EllipsizeMode::End)
        .max_width_chars(24)
        .build()
}

pub(super) fn page(cards: &Cards, empty: &str) -> gtk::Widget {
    if cards.cards.is_empty() {
        let message = gtk::Label::new(Some(translate(empty)));
        message.add_css_class("share-muted");
        message.set_wrap(true);
        return message.upcast();
    }
    gtk::ScrolledWindow::builder()
        .child(&cards.flow)
        .hscrollbar_policy(gtk::PolicyType::Never)
        .vscrollbar_policy(gtk::PolicyType::Automatic)
        .build()
        .upcast()
}
