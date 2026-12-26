#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event {
    Enter,
    Leave,
    EdgeEnter,
    EdgeLeave,
    Menu(bool),
    Drag(bool),
    Keyboard(bool),
    Fullscreen(bool),
    Show,
    Timer,
}
#[derive(Clone, Debug)]
pub struct AutoHide {
    pub visible: bool,
    pub enabled: bool,
    pub fullscreen: bool,
    pub deadline: Option<u64>,
    inside: bool,
    edge: bool,
    menu: bool,
    drag: bool,
    keyboard: bool,
    show_delay: u64,
    hide_delay: u64,
    pending: Option<bool>,
}
impl AutoHide {
    pub fn new(enabled: bool, show: u64, hide: u64, now: u64) -> Self {
        let mut state = Self {
            visible: true,
            enabled,
            fullscreen: false,
            deadline: None,
            inside: false,
            edge: false,
            menu: false,
            drag: false,
            keyboard: false,
            show_delay: show,
            hide_delay: hide,
            pending: None,
        };
        state.reconcile(now);
        state
    }
    pub fn interaction_held(&self) -> bool {
        self.menu || self.drag || self.keyboard
    }
    pub fn dragging(&self) -> bool {
        self.drag
    }
    fn clear(&mut self) {
        self.deadline = None;
        self.pending = None;
    }
    fn arm(&mut self, show: bool, now: u64) {
        if self.pending != Some(show) {
            self.pending = Some(show);
            self.deadline = Some(now.saturating_add(if show {
                self.show_delay
            } else {
                self.hide_delay
            }));
        }
    }
    fn reconcile(&mut self, now: u64) {
        if self.fullscreen {
            self.visible = false;
            self.clear();
            return;
        }
        if self.interaction_held() || !self.enabled {
            self.visible = true;
            self.clear();
            return;
        }
        if self.inside || self.edge {
            if self.visible || self.inside {
                self.visible = true;
                self.clear();
            } else {
                self.arm(true, now);
            }
        } else if self.visible {
            self.arm(false, now);
        } else {
            self.clear();
        }
    }
    pub fn event(&mut self, event: Event, now: u64) {
        match event {
            Event::Enter => self.inside = true,
            Event::Leave => self.inside = false,
            Event::EdgeEnter => self.edge = !self.fullscreen,
            Event::EdgeLeave => self.edge = false,
            Event::Menu(value) => self.menu = value,
            Event::Drag(value) => self.drag = value,
            Event::Keyboard(value) => self.keyboard = value,
            Event::Fullscreen(value) => {
                self.fullscreen = value;
                if value {
                    self.edge = false;
                    self.inside = false;
                }
            }
            Event::Show => {
                self.visible = true;
                self.clear();
            }
            Event::Timer => {
                if self.deadline.is_some_and(|deadline| now >= deadline) {
                    let show = self.pending.unwrap_or(false);
                    self.clear();
                    self.visible = show;
                }
            }
        }
        self.reconcile(now);
    }
    pub fn configure(&mut self, enabled: bool, show: u64, hide: u64, now: u64) {
        self.enabled = enabled;
        self.show_delay = show;
        self.hide_delay = hide;
        self.clear();
        self.reconcile(now);
    }
}
