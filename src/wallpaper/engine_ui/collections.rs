use super::super::engine::workshop::{self, Details};
use super::*;

/// Valve's public collection and item metadata are available without publisher credentials.
pub(super) struct Widgets {
    pub root: gtk::Expander,
    entry: gtk::Entry,
    load: gtk::Button,
    previous: gtk::Button,
    next: gtk::Button,
    filter: gtk::SearchEntry,
    sort: gtk::DropDown,
    info: gtk::Label,
    rows: gtk::Box,
}
impl Widgets {
    pub fn new() -> Self {
        let root = gtk::Expander::new(Some(t(
            "Просмотреть коллекцию внутри Mosaic",
            "Browse a public collection in Mosaic",
        )));
        let body = gtk::Box::new(gtk::Orientation::Vertical, 6);
        pad(&body, 5);
        root.set_child(Some(&body));
        let entry = gtk::Entry::builder()
            .placeholder_text(t(
                "ID или ссылка открытой коллекции",
                "Public collection ID or link",
            ))
            .max_length(240)
            .build();
        body.append(&entry);
        let bar = actions();
        let load = action(t("Загрузить каталог", "Load catalog"));
        let previous = action(t("Назад", "Previous"));
        let next = action(t("Дальше", "Next"));
        for b in [&load, &previous, &next] {
            add(&bar, b);
            b.set_sensitive(false);
        }
        body.append(&bar);
        let filter = gtk::SearchEntry::new();
        filter.set_placeholder_text(Some(t(
            "Фильтр страницы: название или тег",
            "Filter this page by title or tag",
        )));
        body.append(&filter);
        let sort = gtk::DropDown::from_strings(&[
            t("Порядок коллекции", "Collection order"),
            t("Недавно обновлены", "Recently updated"),
            t("Больше подписок", "Most subscribers"),
        ]);
        sort.set_halign(gtk::Align::Start);
        body.append(&sort);
        let info = note("");
        body.append(&info);
        let rows = gtk::Box::new(gtk::Orientation::Vertical, 6);
        body.append(&rows);
        Self {
            root,
            entry,
            load,
            previous,
            next,
            filter,
            sort,
            info,
            rows,
        }
    }
    pub fn bind(self, app: &Rc<App>) {
        let data = Rc::new(RefCell::new(Vec::<Details>::new()));
        let page = Rc::new(Cell::new(0usize));
        let ticket = Rc::new(Cell::new(0u64));
        let rows = self.rows.downgrade();
        let filt = self.filter.downgrade();
        let sorter = self.sort.downgrade();
        let items = data.clone();
        let weak = Rc::downgrade(app);
        let draw = Rc::new(move || {
            let (Some(rows), Some(filter), Some(sort), Some(app)) = (
                rows.upgrade(),
                filt.upgrade(),
                sorter.upgrade(),
                weak.upgrade(),
            ) else {
                return;
            };
            while let Some(c) = rows.first_child() {
                rows.remove(&c);
            }
            let needle = filter.text().trim().to_lowercase();
            let mut ds: Vec<_> = items
                .borrow()
                .iter()
                .filter(|d| {
                    needle.is_empty()
                        || d.title.to_lowercase().contains(&needle)
                        || d.tags
                            .iter()
                            .any(|tag| tag.to_lowercase().contains(&needle))
                })
                .cloned()
                .collect();
            match sort.selected() {
                1 => ds.sort_by_key(|d| std::cmp::Reverse(d.updated)),
                2 => ds.sort_by_key(|d| std::cmp::Reverse(d.subscriptions)),
                _ => (),
            }
            for d in ds {
                let row = gtk::Box::new(gtk::Orientation::Vertical, 2);
                row.add_css_class("mosaic-card");
                pad(&row, 4);
                let title = note(&d.title);
                title.add_css_class("heading");
                row.append(&title);
                let mut fields = vec![format!("#{}", d.id)];
                if let Some(b) = d.bytes {
                    fields.push(glib::format_size(b).to_string());
                }
                if !d.tags.is_empty() {
                    fields.push(d.tags.join(", "));
                }
                row.append(&note(&fields.join(" · ")));
                let bar = actions();
                let open = action(t("Подписка в Steam", "Subscription in Steam"));
                let id = d.id;
                let st = app.status.downgrade();
                open.connect_clicked(move |b| {
                    if let Some(st) = st.upgrade() {
                        uri(b, workshop::item_url(id), &st);
                    }
                });
                let watch = action(t("Отслеживать", "Watch locally"));
                let weak = Rc::downgrade(&app);
                watch.connect_clicked(move |_| {
                    if let Some(a) = weak.upgrade() {
                        let title = d.title.clone();
                        a.edit(
                            move |s| {
                                s.watched.insert(id, title);
                                Ok(())
                            },
                            |a| {
                                a.status.set_text(t(
                                    "Добавлено в наблюдение",
                                    "Added to local watch list",
                                ))
                            },
                        );
                    }
                });
                add(&bar, &open);
                add(&bar, &watch);
                row.append(&bar);
                rows.append(&row);
            }
        });
        {
            let d = draw.clone();
            self.sort.connect_selected_notify(move |_| d());
        }
        {
            let d = draw.clone();
            self.filter.connect_search_changed(move |_| d());
        }
        let entry = self.entry.downgrade();
        let load = self.load.downgrade();
        let prev = self.previous.downgrade();
        let next = self.next.downgrade();
        let info = self.info.downgrade();
        let data_inner = data.clone();
        let ticket2 = ticket.clone();
        let page2 = page.clone();
        let fetch = Rc::new(move |p: usize| {
            let (Some(e), Some(load), Some(prev), Some(next), Some(info)) = (
                entry.upgrade(),
                load.upgrade(),
                prev.upgrade(),
                next.upgrade(),
                info.upgrade(),
            ) else {
                return;
            };
            let Some(id) = workshop::item_id(&e.text()) else {
                return;
            };
            let serial = ticket2.get().wrapping_add(1);
            ticket2.set(serial);
            load.set_sensitive(false);
            prev.set_sensitive(false);
            next.set_sensitive(false);
            info.set_text(t(
                "Получаем метаданные коллекции…",
                "Fetching collection metadata…",
            ));
            let tix = ticket2.clone();
            let d = data_inner.clone();
            let draw = draw.clone();
            let curr = page2.clone();
            glib::spawn_future_local(async move {
                let r = gio::spawn_blocking(move || workshop::collection(id, p)).await;
                if tix.get() != serial {
                    return;
                }
                load.set_sensitive(true);
                match r {
                    Ok(Ok((items, total))) => {
                        curr.set(p);
                        let n = total.div_ceil(workshop::PAGE_SIZE);
                        let count = items.len();
                        d.replace(items);
                        draw();
                        prev.set_sensitive(p > 0);
                        next.set_sensitive(p + 1 < n);
                        info.set_text(&format!(
                            "{} {} / {} · {}: {} · {}",
                            t("Страница", "Page"),
                            (p + 1).min(n),
                            n,
                            t(
                                "Доступные проекты Wallpaper Engine",
                                "Available Wallpaper Engine items"
                            ),
                            count,
                            t(
                                "до 1024 элементов коллекции",
                                "up to 1,024 collection items"
                            )
                        ));
                    }
                    Ok(Err(e)) => info.set_text(&e.to_string()),
                    Err(_) => info.set_text(t("Запрос прерван", "Request interrupted")),
                }
            });
        });
        let f = fetch.clone();
        self.load.connect_clicked(move |_| f(0));
        let f = fetch.clone();
        let pg = page.clone();
        self.previous
            .connect_clicked(move |_| f(pg.get().saturating_sub(1)));
        let pg = page.clone();
        self.next.connect_clicked(move |_| fetch(pg.get() + 1));
        let load = self.load.downgrade();
        let prev = self.previous.downgrade();
        let next = self.next.downgrade();
        let rows = self.rows.downgrade();
        let info = self.info.downgrade();
        self.entry.connect_changed(move |e| {
            ticket.set(ticket.get().wrapping_add(1));
            data.borrow_mut().clear();
            page.set(0);
            if let Some(r) = rows.upgrade() {
                while let Some(c) = r.first_child() {
                    r.remove(&c);
                }
            }
            if let Some(i) = info.upgrade() {
                i.set_text("");
            }
            if let Some(b) = load.upgrade() {
                b.set_sensitive(workshop::item_id(&e.text()).is_some());
            }
            for b in [&prev, &next] {
                if let Some(b) = b.upgrade() {
                    b.set_sensitive(false);
                }
            }
        });
    }
}
