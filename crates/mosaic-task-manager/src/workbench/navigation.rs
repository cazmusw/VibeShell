use crate::locale::t;
use gtk::prelude::*;
#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub enum Page {
    Processes,
    Performance,
    History,
    Startup,
    Users,
    Details,
    Services,
    Network,
    Storage,
    Gpu,
    Power,
    System,
    Settings,
}
impl Page {
    pub const ALL: [Page; 13] = [
        Self::Processes,
        Self::Performance,
        Self::History,
        Self::Startup,
        Self::Users,
        Self::Details,
        Self::Services,
        Self::Network,
        Self::Storage,
        Self::Gpu,
        Self::Power,
        Self::System,
        Self::Settings,
    ];
    pub fn meta(self) -> (&'static str, &'static str, &'static str) {
        match self {
            Self::Processes => (
                "processes",
                t("Процессы", "Processes"),
                "view-list-symbolic",
            ),
            Self::Performance => (
                "performance",
                t("Производительность", "Performance"),
                "utilities-system-monitor-symbolic",
            ),
            Self::History => (
                "history",
                t("История приложений", "App history"),
                "document-open-recent-symbolic",
            ),
            Self::Startup => (
                "startup",
                t("Автозагрузка", "Startup apps"),
                "media-playback-start-symbolic",
            ),
            Self::Users => ("users", t("Пользователи", "Users"), "system-users-symbolic"),
            Self::Details => (
                "details",
                t("Подробности", "Details"),
                "view-list-details-symbolic",
            ),
            Self::Services => (
                "services",
                t("Службы", "Services"),
                "emblem-system-symbolic",
            ),
            Self::Network => ("network", t("Сеть", "Network"), "network-wired-symbolic"),
            Self::Storage => (
                "storage",
                t("Накопители", "Storage"),
                "drive-harddisk-symbolic",
            ),
            Self::Gpu => (
                "gpu",
                t("Графические процессоры", "Graphics"),
                "video-display-symbolic",
            ),
            Self::Power => ("power", t("Энергопотребление", "Power"), "battery-symbolic"),
            Self::System => (
                "system",
                t("Системная информация", "System information"),
                "computer-symbolic",
            ),
            Self::Settings => (
                "settings",
                t("Настройки", "Settings"),
                "preferences-system-symbolic",
            ),
        }
    }
}
pub struct Nav {
    pub widget: gtk::Box,
    pub buttons: Vec<(Page, gtk::ToggleButton)>,
    pub compact: gtk::ToggleButton,
    labels: Vec<gtk::Label>,
    narrow: std::rc::Rc<std::cell::Cell<bool>>,
}
impl Nav {
    pub fn responsive(&self, window: &gtk::ApplicationWindow) {
        let n = self.narrow.clone();
        let labels = self
            .labels
            .iter()
            .map(|l| l.downgrade())
            .collect::<Vec<_>>();
        let compact = self.compact.downgrade();
        window.connect_realize(move |w| {
            let Some(surface) = w.surface() else { return };
            let n = n.clone();
            let labels = labels.clone();
            let compact = compact.clone();
            surface.connect_layout(move |_, width, _| {
                let v = width > 0 && width < 790;
                if n.replace(v) != v {
                    let labels = labels.clone();
                    let compact = compact.clone();
                    gtk::glib::idle_add_local_once(move || {
                        if let Some(b) = compact.upgrade() {
                            for l in &labels {
                                if let Some(l) = l.upgrade() {
                                    l.set_visible(!v && !b.is_active());
                                }
                            }
                        }
                    });
                }
            });
        });
    }
    pub fn new() -> Self {
        let widget = gtk::Box::new(gtk::Orientation::Vertical, 4);
        widget.add_css_class("mosaic-sidebar");
        widget.add_css_class("task-nav");
        widget.add_css_class("mosaic-nav");
        let compact = gtk::ToggleButton::new();
        compact.set_child(Some(&super::glyph::glyph("compact", 18)));
        compact.set_halign(gtk::Align::Start);
        let caption = t("Свернуть навигацию", "Compact navigation");
        compact.set_tooltip_text(Some(caption));
        compact.update_property(&[gtk::accessible::Property::Label(caption)]);
        widget.append(&compact);
        let list = gtk::Box::new(gtk::Orientation::Vertical, 2);
        let scroll = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .vscrollbar_policy(gtk::PolicyType::Automatic)
            .propagate_natural_width(true)
            .vexpand(true)
            .child(&list)
            .build();
        widget.append(&scroll);
        let mut buttons: Vec<(Page, gtk::ToggleButton)> = Vec::new();
        let mut labels = Vec::new();
        for page in Page::ALL {
            let (_, title, icon) = page.meta();
            let b = gtk::ToggleButton::new();
            b.add_css_class("task-nav-item");
            if let Some((_, first)) = buttons.first() {
                b.set_group(Some(first));
            }
            let row = gtk::Box::new(gtk::Orientation::Horizontal, 10);
            let _ = icon;
            let image = super::glyph::glyph(page.meta().0, 18);
            row.append(&image);
            let text = gtk::Label::builder().label(title).xalign(0.).build();
            row.append(&text);
            b.set_child(Some(&row));
            b.set_tooltip_text(Some(title));
            b.update_property(&[gtk::accessible::Property::Label(title)]);
            if matches!(page, Page::Startup | Page::Network | Page::Settings) {
                let separator = gtk::Separator::new(gtk::Orientation::Horizontal);
                separator.set_margin_top(3);
                separator.set_margin_bottom(3);
                list.append(&separator);
            }
            list.append(&b);
            buttons.push((page, b));
            labels.push(text);
        }
        let narrow = std::rc::Rc::new(std::cell::Cell::new(false));
        let n = narrow.clone();
        let lbl = labels.clone();
        compact.connect_toggled(move |b| {
            for label in &lbl {
                label.set_visible(!b.is_active() && !n.get());
            }
        });
        Self {
            widget,
            buttons,
            compact,
            labels,
            narrow,
        }
    }
}
