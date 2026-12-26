use super::*;

pub(super) struct DockView {
    pub(super) dock: Dock,
    pub(super) monitor: RefCell<Option<gdk::Monitor>>,
    pub(super) geometry: Cell<Option<gdk::Rectangle>>,
    pub(super) popup: RefCell<Option<DockMenu>>,
    pub(super) cards: RefCell<Option<WindowCards>>,
    pub(super) cards_timer: RefCell<Option<glib::SourceId>>,
}
impl DockView {
    pub(super) fn new(app: &gtk::Application) -> Rc<Self> {
        Rc::new(Self {
            dock: Dock::new(app, None),
            monitor: RefCell::new(None),
            geometry: Cell::new(None),
            popup: RefCell::new(None),
            cards: RefCell::new(None),
            cards_timer: RefCell::new(None),
        })
    }
    pub(super) fn place(&self, monitor: Option<&gdk::Monitor>) {
        let geometry = monitor.map(|m| m.geometry());
        let changed = self.monitor.borrow().as_ref() != monitor;
        if changed || self.geometry.get() != geometry {
            self.close_cards();
            self.close_popup();
            *self.monitor.borrow_mut() = monitor.cloned();
            self.geometry.set(geometry);
            self.dock.set_monitor(monitor);
        }
    }
    pub(super) fn card_is_current(&self, generation: &Rc<()>, key: (u64, u32)) -> bool {
        self.cards.borrow().as_ref().is_some_and(|open| {
            Rc::ptr_eq(&open.generation, generation) && open.rows.iter().any(|row| row.key == key)
        })
    }

    pub(super) fn close_cards(&self) {
        if let Some(timer) = self.cards_timer.borrow_mut().take() {
            timer.remove();
        }
        let open = self.cards.borrow_mut().take();
        if let Some(open) = open {
            if let Some(tick) = open.motion_tick.take() {
                tick.remove();
            }
            open.popup.popdown();
            if open.popup.parent().is_some() {
                open.popup.unparent();
            }
            self.dock.menu(false);
        }
    }

    pub(super) fn defer_cards_close(self: &Rc<Self>, delay_ms: u64) {
        if let Some(timer) = self.cards_timer.borrow_mut().take() {
            timer.remove();
        }
        if self
            .cards
            .borrow()
            .as_ref()
            .is_none_or(|open| open.keyboard.get())
        {
            return;
        }
        let weak = Rc::downgrade(self);
        let timer =
            glib::timeout_add_local_once(std::time::Duration::from_millis(delay_ms), move || {
                if let Some(v) = weak.upgrade() {
                    v.cards_timer.borrow_mut().take();
                    v.close_cards();
                }
            });
        *self.cards_timer.borrow_mut() = Some(timer);
    }

    pub(super) fn close_popup(&self) {
        let open = self.popup.borrow_mut().take();
        if let Some(DockMenu { popup: p, .. }) = open {
            p.popdown();
            if p.parent().is_some() {
                p.unparent();
            }
            self.dock.menu(false);
        }
    }
}
pub(super) struct WindowCards {
    pub(super) app: String,
    pub(super) rows: Vec<WindowCard>,
    pub(super) list: gtk::Box,
    pub(super) keyboard: Cell<bool>,
    pub(super) popup: gtk::Popover,
    pub(super) viewport: gtk::Viewport,
    pub(super) anchor: glib::WeakRef<gtk::Button>,
    pub(super) generation: Rc<()>,
    pub(super) motion_tick: Cell<Option<gtk::TickCallbackId>>,
}
pub(super) struct DockMenu {
    pub(super) app: String,
    pub(super) windows: Vec<(u64, u32)>,
    pub(super) rows: Vec<((u64, u32), gtk::Box)>,
    pub(super) popup: gtk::Popover,
}
pub(super) struct WindowCard {
    pub(super) key: (u64, u32),
    pub(super) button: gtk::Button,
    pub(super) item: gtk::Overlay,
    pub(super) close: gtk::Button,
    pub(super) title: gtk::Label,
    pub(super) status: Cell<&'static str>,
    pub(super) preview: CardPreview,
}
pub(super) struct CachedFrame {
    pub(super) key: (u64, u32),
    pub(super) identifier: String,
    pub(super) texture: gdk::Texture,
    pub(super) captured: Instant,
}
pub(super) struct CardPreview {
    pub(super) stack: gtk::Stack,
    pub(super) picture: gtk::Picture,
    pub(super) identifier: RefCell<Option<String>>,
    pub(super) last_attempt: Cell<Option<Instant>>,
}
impl CardPreview {
    pub(super) fn new(fallback: &gtk::Box, capture_available: bool, height: i32) -> Self {
        let picture = gtk::Picture::builder()
            .content_fit(gtk::ContentFit::Contain)
            .can_shrink(true)
            .build();
        let stack = gtk::Stack::new();
        stack.add_named(fallback, Some("fallback"));
        if capture_available {
            let canvas = gtk::Overlay::new();
            canvas.set_height_request(height);
            canvas.add_css_class("dock-window-preview");
            canvas.add_overlay(&picture);
            stack.add_named(&canvas, Some("frame"));
        }
        Self {
            stack,
            picture,
            identifier: RefCell::new(None),
            last_attempt: Cell::new(None),
        }
    }
    pub(super) fn invalidate(&self, identifier: Option<&str>) -> bool {
        let invalid = self
            .identifier
            .borrow()
            .as_deref()
            .is_some_and(|current| Some(current) != identifier);
        if invalid {
            self.identifier.borrow_mut().take();
            self.picture.set_paintable(gdk::Paintable::NONE);
            self.stack.set_visible_child_name("fallback");
            self.last_attempt.set(None);
        }
        invalid
    }
    pub(super) fn display(&self, identifier: String, image: &gdk::Texture) {
        self.picture.set_paintable(Some(image));
        *self.identifier.borrow_mut() = Some(identifier);
        self.stack.set_visible_child_name("frame");
    }
}
impl WindowCard {
    pub(super) fn visible_in(&self, scroll: &gtk::ScrolledWindow) -> bool {
        self.button.compute_bounds(scroll).is_some_and(|bounds| {
            bounds.x() + bounds.width() > 0.
                && bounds.x() < scroll.width() as f32
                && bounds.y() + bounds.height() > 0.
                && bounds.y() < scroll.height() as f32
        })
    }

    pub(super) fn update(&self, window: &Window) {
        self.title.set_text(if window.title.is_empty() {
            "Окно"
        } else {
            &window.title
        });
        self.status.set(if window.minimized {
            "Свёрнуто"
        } else if window.active {
            "Активно"
        } else {
            "Открыто"
        });
        let close_label = format!("Закрыть окно: {}", self.title.text());
        self.close
            .update_property(&[gtk::accessible::Property::Label(&close_label)]);
        self.close.set_tooltip_text(Some(&close_label));
        self.describe();
    }
    pub(super) fn describe(&self) {
        let mut description = format!("{}. {}.", self.title.text(), self.status.get());
        if self.preview.identifier.borrow().is_some() {
            description.push_str(" Миниатюра окна.");
        }
        self.button
            .update_property(&[gtk::accessible::Property::Label(&description)]);
    }
}
