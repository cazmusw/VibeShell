use super::activation::{DesktopSource, OpenTarget};
use super::*;

#[derive(Clone)]
pub(super) struct NoticeKey {
    pub(super) id: u32,
    pub(super) sender: String,
    generation: Rc<()>,
}

impl NoticeKey {
    fn same(&self, id: u32, sender: &str, generation: &Rc<()>) -> bool {
        self.id == id && self.sender == sender && Rc::ptr_eq(&self.generation, generation)
    }
}

#[derive(Default)]
pub(super) struct Notice {
    pub(super) id: u32,
    pub(super) sender: String,
    pub(super) source: Option<DesktopSource>,
    pub(super) app: String,
    pub(super) icon: Option<String>,
    pub(super) image: NotificationImage,
    pub(super) summary: String,
    pub(super) body: String,
    pub(super) actions: Vec<(String, String)>,
    pub(super) critical: bool,
    pub(super) transient: bool,
    pub(super) timeout: Option<Duration>,
    pub(super) deadline: Option<Instant>,
    pub(super) generation: Rc<()>,
}

impl Notice {
    pub(super) fn key(&self) -> NoticeKey {
        NoticeKey {
            id: self.id,
            sender: self.sender.clone(),
            generation: self.generation.clone(),
        }
    }
}

pub(super) struct HistoryItem {
    pub(super) id: u32,
    pub(super) sender: String,
    pub(super) source: Option<DesktopSource>,
    pub(super) app: String,
    pub(super) summary: String,
    pub(super) body: String,
    pub(super) time: glib::GString,
    pub(super) image: NotificationImage,
    pub(super) generation: Rc<()>,
}

impl HistoryItem {
    pub(super) fn key(&self) -> NoticeKey {
        NoticeKey {
            id: self.id,
            sender: self.sender.clone(),
            generation: self.generation.clone(),
        }
    }
}

#[derive(Clone, Default)]
pub(super) struct NotificationImage {
    pub(super) texture: Option<gdk::Texture>,
    pub(super) request: Option<Rc<PathBuf>>,
}

impl NotificationImage {
    fn waits_for(&self, request: &Rc<PathBuf>) -> bool {
        self.request
            .as_ref()
            .is_some_and(|pending| Rc::ptr_eq(pending, request))
    }

    fn receive(&mut self, request: &Rc<PathBuf>, texture: Option<&gdk::Texture>) -> bool {
        if !self.waits_for(request) {
            return false;
        }
        self.request = None;
        if let Some(texture) = texture {
            self.texture = Some(texture.clone());
            return true;
        }
        false
    }
}

#[derive(Default)]
pub(super) struct State {
    pub(super) next_id: u32,
    pub(super) entries: VecDeque<Notice>,
    pub(super) history: VecDeque<HistoryItem>,
    pub(super) quiet: bool,
}

impl State {
    pub(super) fn submit(&mut self, mut notice: Notice, replaces: u32) -> (u32, Option<Notice>) {
        let replacement = self
            .entries
            .iter()
            .position(|entry| entry.id == replaces && entry.sender == notice.sender);
        let id = if replacement.is_some() {
            replaces
        } else {
            loop {
                self.next_id = self.next_id.wrapping_add(1).max(1);
                if self.entries.iter().all(|entry| entry.id != self.next_id) {
                    break self.next_id;
                }
            }
        };
        notice.id = id;
        self.remember(&notice);
        if self.quiet && !notice.critical {
            if let Some(index) = replacement {
                self.entries.remove(index);
            }
            return (id, Some(notice));
        }
        if let Some(index) = replacement {
            self.entries[index] = notice;
            return (id, None);
        }
        let removed = (self.entries.len() >= MAX_PENDING)
            .then(|| self.entries.remove(VISIBLE).expect("pending notification"));
        self.entries.push_back(notice);
        (id, removed)
    }

    fn remember(&mut self, notice: &Notice) {
        self.history.retain(|entry| entry.id != notice.id);
        if notice.transient {
            return;
        }
        let time = glib::DateTime::now_local()
            .and_then(|now| now.format("%H:%M"))
            .unwrap_or_default();
        self.history.push_front(HistoryItem {
            id: notice.id,
            generation: notice.generation.clone(),
            sender: notice.sender.clone(),
            source: notice.source.clone(),
            app: notice.app.clone(),
            summary: notice.summary.clone(),
            body: notice.body.clone(),
            time,
            image: notice.image.clone(),
        });
        self.history.truncate(MAX_HISTORY);
    }

    pub(super) fn has_live_key(&self, key: &NoticeKey) -> bool {
        self.entries
            .iter()
            .any(|entry| key.same(entry.id, &entry.sender, &entry.generation))
    }

    pub(super) fn open_target(&self, key: &NoticeKey) -> Option<OpenTarget> {
        if let Some(entry) = self.entries.iter().find(|entry| entry.id == key.id) {
            if !key.same(entry.id, &entry.sender, &entry.generation) {
                return None;
            }
            return if entry.actions.iter().any(|(key, _)| key == "default") {
                Some(OpenTarget::Default)
            } else {
                entry.source.clone().map(OpenTarget::Source)
            };
        }
        self.history
            .iter()
            .find(|item| key.same(item.id, &item.sender, &item.generation))
            .and_then(|item| item.source.clone())
            .map(OpenTarget::Source)
    }

    pub(super) fn sender_disconnected(&mut self, sender: &str) -> (bool, bool) {
        let mut banners = false;
        let mut history = false;
        for notice in &mut self.entries {
            if notice.sender == sender {
                banners |= !notice.actions.is_empty() || notice.source.is_some();
                notice.actions.clear();
                notice.source = None;
            }
        }
        for item in &mut self.history {
            if item.sender == sender {
                history = true;
                item.source = None;
            }
        }
        (banners, history)
    }

    pub(super) fn waits_for_image(&self, request: &Rc<PathBuf>) -> bool {
        self.entries
            .iter()
            .any(|entry| entry.image.waits_for(request))
            || self
                .history
                .iter()
                .any(|item| item.image.waits_for(request))
    }

    pub(super) fn receive_image(
        &mut self,
        request: &Rc<PathBuf>,
        texture: Option<&gdk::Texture>,
    ) -> (bool, bool) {
        let visible = self
            .entries
            .iter_mut()
            .enumerate()
            .find(|(_, entry)| entry.image.waits_for(request))
            .is_some_and(|(index, entry)| entry.image.receive(request, texture) && index < VISIBLE);
        let history = self
            .history
            .iter_mut()
            .any(|item| item.image.receive(request, texture));
        (visible, history)
    }

    pub(super) fn set_quiet(&mut self, quiet: bool) -> VecDeque<Notice> {
        if std::mem::replace(&mut self.quiet, quiet) == quiet || !quiet {
            return VecDeque::new();
        }
        let (remaining, closed) = std::mem::take(&mut self.entries)
            .into_iter()
            .partition(|entry| entry.critical);
        self.entries = remaining;
        closed
    }

    pub(super) fn show(&mut self, now: Instant) {
        for entry in self.entries.iter_mut().take(VISIBLE) {
            if let Some(timeout) = entry.timeout {
                entry.deadline.get_or_insert(now + timeout);
            }
        }
    }

    pub(super) fn expire(&mut self, now: Instant) -> Vec<Notice> {
        let mut closed = Vec::new();
        let mut index = 0;
        while index < self.entries.len() {
            if self.entries[index]
                .deadline
                .is_some_and(|deadline| deadline <= now)
            {
                closed.push(self.entries.remove(index).expect("existing notification"));
            } else {
                index += 1;
            }
        }
        closed
    }
}
