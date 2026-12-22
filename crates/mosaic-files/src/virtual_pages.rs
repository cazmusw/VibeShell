//! The two dashboard addresses are navigation entries, not filesystem objects.
mod cards;
mod drives;
mod recent;

use crate::{browser::Browser, locale::tr, tab::Tab};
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
    heading(&body, page.title(), "files-dashboard-title");
    heading(
        &body,
        tr(if page == Page::Home {
            "Быстрый доступ"
        } else {
            "Папки"
        }),
        "files-dashboard-section",
    );
    let folders = card_grid();
    body.append(&folders);
    cards::user_folders(&folders, &actions);
    match page {
        Page::Home => {
            heading(&body, tr("Недавние файлы"), "files-dashboard-section");
            recent::append(&body, &actions);
            heading(&body, tr("Избранное"), "files-dashboard-section");
            cards::favorites(&body, &actions);
        }
        Page::Computer => {
            heading(&body, tr("Устройства и диски"), "files-dashboard-section");
            drives::append(&body, &actions);
        }
    }
    gtk::ScrolledWindow::builder()
        .hscrollbar_policy(gtk::PolicyType::Never)
        .vexpand(true)
        .hexpand(true)
        .child(&body)
        .build()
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
        .column_spacing(12)
        .row_spacing(12)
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
