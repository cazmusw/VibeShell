//! The two dashboard addresses are navigation entries, not filesystem objects.
mod cards;
mod counts;
mod drives;
mod home;
mod recent;

use crate::{browser::Browser, locale::tr, tab::Tab};
use counts::Surface;
use gtk::{gio, glib, pango, prelude::*};
use std::rc::Weak;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Page {
    Home,
    Computer,
}

impl Page {
    pub(crate) const fn uri(self) -> &'static str {
        match self {
            Self::Home => "mosaic-files:///home",
            Self::Computer => "mosaic-files:///computer",
        }
    }
    pub(crate) fn location(self) -> gio::File {
        gio::File::for_uri(self.uri())
    }
    pub(crate) fn from_uri(uri: &str) -> Option<Self> {
        [Self::Home, Self::Computer]
            .into_iter()
            .find(|p| p.uri() == uri)
    }
    pub(crate) fn title(self) -> &'static str {
        tr(match self {
            Self::Home => "Главная",
            Self::Computer => "Этот компьютер",
        })
    }
}

/// Weak owners keep the discarded page and any in-flight metadata query independent of the tab.
#[derive(Clone)]
pub(crate) struct Actions {
    pub tab: Weak<Tab>,
    pub browser: Weak<Browser>,
}

pub(crate) fn build(page: Page, actions: Actions) -> gtk::ScrolledWindow {
    let body = gtk::Box::new(gtk::Orientation::Vertical, 12);
    body.add_css_class("files-dashboard");
    let surface = Surface::new(actions, &body, page);
    match page {
        Page::Home => home::populate(&body, &surface),
        Page::Computer => {
            heading(&body, page.title(), "files-dashboard-title");
            heading(&body, tr("Папки"), "files-dashboard-section");
            let folders = card_grid();
            body.append(&folders);
            cards::user_folders(&folders, &surface);
            heading(&body, tr("Устройства и диски"), "files-dashboard-section");
            drives::append(&body, &surface);
        }
    }
    let scroll = gtk::ScrolledWindow::builder()
        .hscrollbar_policy(gtk::PolicyType::Never)
        .vexpand(true)
        .hexpand(true)
        .child(&body)
        .build();
    if page == Page::Home {
        // React to usable content width, not monitor/window width: the sidebar and
        // details panel resize independently. No frame polling or new min size.
        let weak = body.downgrade();
        let resize = move |adjustment: &gtk::Adjustment| {
            if let Some(body) = weak.upgrade() {
                if adjustment.page_size() >= 540.0 {
                    body.add_css_class("files-home-wide");
                } else {
                    body.remove_css_class("files-home-wide");
                }
            }
        };
        let width = scroll.hadjustment();
        resize(&width);
        width.connect_page_size_notify(resize);
    }
    scroll
}

fn label(value: &str) -> gtk::Label {
    let l = gtk::Label::new(Some(value));
    l.set_xalign(0.0);
    l.set_ellipsize(pango::EllipsizeMode::Middle);
    l.set_tooltip_text(Some(value));
    l
}

fn heading(parent: &gtk::Box, text: &str, class: &str) {
    let title = gtk::Label::builder()
        .label(text)
        .xalign(0.)
        .accessible_role(gtk::AccessibleRole::Heading)
        .build();
    title.add_css_class(class);
    parent.append(&title);
}

fn note(parent: &gtk::Box, text: &str) -> gtk::Label {
    let value = gtk::Label::builder()
        .label(text)
        .xalign(0.)
        .wrap(true)
        .build();
    value.add_css_class("files-dashboard-empty");
    parent.append(&value);
    value
}

fn card_grid() -> gtk::FlowBox {
    let grid = gtk::FlowBox::builder()
        .selection_mode(gtk::SelectionMode::None)
        .homogeneous(true)
        .min_children_per_line(1)
        .max_children_per_line(3)
        .column_spacing(8)
        .row_spacing(8)
        .valign(gtk::Align::Start)
        .hexpand(true)
        .build();
    grid.add_css_class("files-dashboard-cards");
    grid
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn filesystem_locations_never_become_dashboards() {
        for p in [Page::Home, Page::Computer] {
            assert_eq!(Page::from_uri(p.uri()), Some(p));
        }
        for uri in [
            "file:///home",
            "computer:///",
            "mosaic-files:///home/child",
            "trash:///",
        ] {
            assert_eq!(Page::from_uri(uri), None);
        }
    }
}
