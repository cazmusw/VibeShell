use super::*;
use crate::wallpaper::{Playlist, tr};

pub(super) struct Editor {
    pub widget: gtk::Box,
    list: gtk::StringList,
    selection: gtk::DropDown,
    values: RefCell<Vec<PathBuf>>,
    interval: gtk::SpinButton,
    shuffle: gtk::Switch,
    timing: super::schedule::Controls,
    up: gtk::Button,
    down: gtk::Button,
    remove: gtk::Button,
}
impl Editor {
    pub fn new(source: Rc<RefCell<Option<PathBuf>>>, status: &gtk::Label) -> Rc<Self> {
        let widget = gtk::Box::new(gtk::Orientation::Vertical, 8);
        let list = gtk::StringList::new(&[]);
        let selection = gtk::DropDown::new(Some(list.clone()), gtk::Expression::NONE);
        selection.update_property(&[gtk::accessible::Property::Label(tr(
            "Элементы плейлиста",
            "Playlist entries",
        ))]);
        let add = gtk::Button::with_label(tr("Добавить выбранный файл", "Add selected file"));
        let up = gtk::Button::with_label(tr("Выше", "Up"));
        let down = gtk::Button::with_label(tr("Ниже", "Down"));
        let remove = gtk::Button::with_label(tr("Убрать", "Remove"));
        let buttons = gtk::Box::new(gtk::Orientation::Horizontal, 4);
        for b in [&up, &down, &remove] {
            buttons.append(b);
        }
        let interval = gtk::SpinButton::with_range(5.0, 86_400.0, 5.0);
        let shuffle = gtk::Switch::new();
        let timing = super::schedule::Controls::new(&interval, &shuffle);
        widget.append(&timing.body);
        widget.append(&selection);
        widget.append(&add);
        widget.append(&buttons);
        widget.append(&preferences::row(
            tr("Интервал в секундах", "Interval in seconds"),
            None,
            &interval,
        ));
        widget.append(&preferences::row(
            tr("Случайный порядок", "Shuffle"),
            None,
            &shuffle,
        ));
        let state = Rc::new(Self {
            widget,
            list,
            selection,
            values: RefCell::default(),
            interval,
            shuffle,
            timing,
            up,
            down,
            remove,
        });
        let weak = Rc::downgrade(&state);
        state.selection.connect_selected_notify(move |_| {
            if let Some(e) = weak.upgrade() {
                e.actions();
            }
        });
        add.connect_clicked({
            let weak = Rc::downgrade(&state);
            let status = status.downgrade();
            move |_| {
                let (Some(e), Some(status)) = (weak.upgrade(), status.upgrade()) else {
                    return;
                };
                let Some(path) = source.borrow().clone().filter(|p| Playlist::allows(p)) else {
                    status.set_text(tr(
                        "Сначала выберите изображение или видео.",
                        "Choose an image or video first.",
                    ));
                    return;
                };
                let mut rows = e.values.borrow_mut();
                if rows.len() >= Playlist::MAX {
                    status.set_text(tr("Не более 64 файлов.", "Up to 64 files."));
                    return;
                }
                if let Some(i) = rows.iter().position(|v| v == &path) {
                    drop(rows);
                    e.selection.set_selected(i as u32);
                    return;
                }
                rows.push(path);
                let index = rows.len() - 1;
                drop(rows);
                e.refresh(index);
            }
        });
        for (button, delta) in [(&state.up, -1), (&state.down, 1), (&state.remove, 0)] {
            let weak = Rc::downgrade(&state);
            button.connect_clicked(move |_| {
                let Some(e) = weak.upgrade() else {
                    return;
                };
                let i = e.selection.selected() as usize;
                let mut rows = e.values.borrow_mut();
                if i >= rows.len() {
                    return;
                }
                let target = if delta == 0 {
                    rows.remove(i);
                    i.min(rows.len().saturating_sub(1))
                } else {
                    let Some(j) = i.checked_add_signed(delta) else {
                        return;
                    };
                    if j >= rows.len() {
                        return;
                    }
                    rows.swap(i, j);
                    j
                };
                drop(rows);
                e.refresh(target);
            });
        }
        state.actions();
        state
    }
    fn actions(&self) {
        let n = self.values.borrow().len();
        let i = self.selection.selected() as usize;
        self.selection.set_tooltip_text(
            self.values
                .borrow()
                .get(i)
                .map(|p| p.to_string_lossy())
                .as_deref(),
        );
        self.up.set_sensitive(i < n && i > 0);
        self.down.set_sensitive(i < n.saturating_sub(1));
        self.remove.set_sensitive(i < n);
    }
    fn refresh(&self, pos: usize) {
        let rows: Vec<String> = self
            .values
            .borrow()
            .iter()
            .map(|p| {
                p.file_name()
                    .unwrap_or(p.as_os_str())
                    .to_string_lossy()
                    .chars()
                    .take(80)
                    .collect()
            })
            .collect();
        let texts: Vec<&str> = rows.iter().map(String::as_str).collect();
        self.list.splice(0, self.list.n_items(), &texts);
        self.selection.set_selected(if rows.is_empty() {
            gtk::INVALID_LIST_POSITION
        } else {
            pos.min(rows.len() - 1) as u32
        });
        self.actions();
    }
    pub fn set(&self, value: &Playlist) {
        self.timing.set(value.timing);
        self.values.replace(value.entries.clone());
        self.interval.set_value(value.interval_seconds.into());
        self.shuffle.set_active(value.shuffle);
        self.refresh(0);
    }
    pub fn get(&self) -> Playlist {
        Playlist {
            entries: self.values.borrow().clone(),
            interval_seconds: self.interval.value_as_int() as u32,
            shuffle: self.shuffle.is_active(),
            timing: self.timing.get(),
        }
    }
}
