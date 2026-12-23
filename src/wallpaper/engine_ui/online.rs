use super::super::engine::workshop::{self, Details};
use super::*;

pub(super) struct Workshop {
    pub page: gtk::Box,
    collection: super::collections::Widgets,
    poster: Rc<super::poster::Poster>,
    query: gtk::Entry,
    sort: gtk::DropDown,
    browse: gtk::Button,
    external: gtk::Button,
    id: gtk::Entry,
    lookup: gtk::Button,
    result: gtk::Label,
    track: gtk::Button,
    open: gtk::Button,
}
impl Workshop {
    pub fn new() -> Self {
        let page = gtk::Box::new(gtk::Orientation::Vertical, 8);
        let body = gtk::Box::new(gtk::Orientation::Vertical, 10);
        pad(&body, 6);
        page.append(&scroller(&body));
        let header = note(t(
            "Открытый каталог Wallpaper Engine",
            "Wallpaper Engine public catalog",
        ));
        header.add_css_class("mosaic-section-title");
        body.append(&header);
        body.append(&note(t(
            "Откройте анонимный поиск по Workshop и выберите проект. Его сведения появятся здесь.",
            "Open anonymous Workshop search and select a project to see its details here.",
        )));
        let query = gtk::Entry::builder()
            .placeholder_text(t("Название или теги", "Title or tags"))
            .max_length(128)
            .build();
        body.append(&query);
        let bar = actions();
        let sort =
            gtk::DropDown::from_strings(&[t("Популярные", "Trending"), t("Новые", "Latest")]);
        let browse = action(t("Поиск в Workshop…", "Search Workshop…"));
        let external = action(t("Во внешнем браузере", "Open in external browser"));
        add(&bar, &sort);
        add(&bar, &browse);
        add(&bar, &external);
        body.append(&bar);
        body.append(&gtk::Separator::new(gtk::Orientation::Horizontal));
        let id = gtk::Entry::builder()
            .placeholder_text(t(
                "ID или ссылка steamcommunity.com",
                "ID or steamcommunity.com link",
            ))
            .max_length(240)
            .build();
        body.append(&id);
        let lookup = action(t("Показать сведения", "Get item details"));
        lookup.set_halign(gtk::Align::Start);
        body.append(&lookup);
        let result = note("");
        body.append(&result);
        let poster = super::poster::Poster::new();
        body.append(&poster.root);
        let tools = actions();
        let open = action(t(
            "Подписка на странице Steam",
            "Manage subscription in Steam",
        ));
        let track = action(t("Отслеживать установку", "Watch for installation"));
        open.set_sensitive(false);
        track.set_sensitive(false);
        add(&tools, &open);
        add(&tools, &track);
        body.append(&tools);
        body.append(&note(t("Подписка, отмена и загрузка подтверждаются в Steam. Mosaic не получает учётные данные и не проверяет лицензию по локальным файлам.","Steam handles subscriptions, cancellation and downloads. Mosaic neither reads credentials nor infers license ownership from installed files.")));
        let collection = super::collections::Widgets::new();
        body.append(&collection.root);
        Self {
            collection,
            poster,
            page,
            query,
            sort,
            browse,
            external,
            id,
            lookup,
            result,
            track,
            open,
        }
    }
    pub fn bind(self, app: &Rc<App>) {
        self.collection.bind(app);
        let q = self.query.clone();
        let sort = self.sort.clone();
        let st = app.status.clone();
        self.external.connect_clicked(move |b| {
            uri(
                b,
                workshop::browse_url(&q.text(), sort.selected() == 1),
                &st,
            )
        });
        let q = self.query.clone();
        let sort = self.sort.clone();
        let entry = self.id.downgrade();
        let lookup = self.lookup.downgrade();
        let status = app.status.downgrade();
        self.browse.connect_clicked(move |button|{
            let url=workshop::browse_url(&q.text(),sort.selected()==1);let (entry,lookup,status)=(entry.clone(),lookup.clone(),status.clone());
            let button=button.downgrade();if let Some(b)=button.upgrade(){b.set_sensitive(false)}
            glib::spawn_future_local(async move{
                let result=gio::spawn_blocking(move||{
                    use std::process::{Command,Stdio};
                    let bin=option_env!("MOSAIC_WORKSHOP_BROWSER").unwrap_or("mosaic-workshop-browser");
                    let output=Command::new(bin).arg(url).stdin(Stdio::null()).stderr(Stdio::null()).output()?;
                    if !output.status.success(){return Err(io::Error::other("Workshop window unavailable"))}
                    let id=String::from_utf8_lossy(&output.stdout);if id.trim().is_empty(){return Ok(None)}
                    workshop::item_id(id.trim()).map(Some).ok_or_else(||io::Error::other("Invalid selection"))
                }).await;
                if let Some(b)=button.upgrade(){b.set_sensitive(true)}
                match result{
                    Ok(Ok(Some(id)))=>if let(Some(en),Some(b))=(entry.upgrade(),lookup.upgrade()){en.set_text(&id.to_string());b.emit_clicked();},
                    Ok(Ok(None))=>(),_=>if let Some(label)=status.upgrade(){label.set_text(t("Не удалось открыть изолированный поиск. Используйте внешний браузер.","Could not open isolated search. Use the external browser instead."))}
                }
            });
        });
        let b = self.browse.downgrade();
        self.query.connect_activate(move |_| {
            if let Some(b) = b.upgrade() {
                b.emit_clicked();
            }
        });
        let chosen = Rc::new(RefCell::new(None::<Details>));
        let gen_ = Rc::new(Cell::new(0u64));
        let state = chosen.clone();
        let result = self.result.clone();
        let go = self.open.clone();
        let watch = self.track.clone();
        let gen_search = gen_.clone();
        let lookup = self.lookup.clone();
        let reset_poster = self.poster.clone();
        self.id.connect_changed(move |entry| {
            reset_poster.set(None);
            gen_search.set(gen_search.get().wrapping_add(1));
            state.replace(None);
            result.set_text("");
            go.set_sensitive(false);
            watch.set_sensitive(false);
            lookup.set_sensitive(workshop::item_id(&entry.text()).is_some());
        });
        self.lookup.set_sensitive(false);
        let en = self.id.clone();
        let result = self.result.clone();
        let go = self.open.clone();
        let watch = self.track.clone();
        let selected = chosen.clone();
        let image = self.poster;
        self.lookup.connect_clicked(move |b| {
            let image = image.clone();
            let Some(id) = workshop::item_id(&en.text()) else {
                return;
            };
            let ticket = gen_.get().wrapping_add(1);
            gen_.set(ticket);
            b.set_sensitive(false);
            go.set_sensitive(false);
            watch.set_sensitive(false);
            result.set_text(t(
                "Запрашиваем публичные данные Steam…",
                "Requesting public details from Steam…",
            ));
            let gen_ = gen_.clone();
            let selected = selected.clone();
            let go = go.downgrade();
            let watch = watch.downgrade();
            let label = result.downgrade();
            let button = b.downgrade();
            glib::spawn_future_local(async move {
                let got = gio::spawn_blocking(move || workshop::lookup(id)).await;
                if gen_.get() != ticket {
                    return;
                }
                let (Some(res), Some(go), Some(w), Some(b)) = (
                    label.upgrade(),
                    go.upgrade(),
                    watch.upgrade(),
                    button.upgrade(),
                ) else {
                    return;
                };
                b.set_sensitive(true);
                match got {
                    Ok(Ok(d)) => {
                        let mut fields = vec![d.title.clone(), format!("Workshop #{}", d.id)];
                        if !d.creator.is_empty() {
                            fields.push(format!(
                                "{}: {}",
                                t("Steam ID автора", "Creator Steam ID"),
                                d.creator
                            ));
                        }
                        if let Some(size) = d.bytes {
                            fields.push(glib::format_size(size).to_string());
                        }
                        if let Some(count) = d.subscriptions {
                            fields.push(format!("{}: {count}", t("Подписок", "Subscribers")));
                        }
                        if let Some(time) = d
                            .updated
                            .and_then(|ts| glib::DateTime::from_unix_local(ts).ok())
                            .and_then(|d| d.format("%Y-%m-%d").ok())
                        {
                            fields.push(format!("{}: {time}", t("Обновлён", "Updated")));
                        }
                        if !d.tags.is_empty() {
                            fields.push(d.tags.join(", "));
                        }
                        res.set_text(&fields.join("\n"));
                        go.set_sensitive(true);
                        w.set_sensitive(true);
                        image.set(d.preview.clone());
                        selected.replace(Some(d));
                    }
                    Ok(Err(e)) => res.set_text(&format!(
                        "{}: {e}",
                        t("Не удалось получить проект", "Could not fetch item")
                    )),
                    Err(_) => res.set_text(t("Запрос прерван", "Request interrupted")),
                }
            });
        });
        let b = self.lookup.downgrade();
        self.id.connect_activate(move |_| {
            if let Some(b) = b.upgrade()
                && b.is_sensitive()
            {
                b.emit_clicked();
            }
        });
        let st = app.status.clone();
        let sel = chosen.clone();
        self.open.connect_clicked(move |b| {
            if let Some(d) = sel.borrow().as_ref() {
                uri(b, workshop::item_url(d.id), &st);
            }
        });
        let weak = Rc::downgrade(app);
        self.track.connect_clicked(move |_| {
            if let (Some(a), Some(d)) = (weak.upgrade(), chosen.borrow().clone()) {
                a.edit(
                    move |s| {
                        s.watched.insert(d.id, d.title);
                        Ok(())
                    },
                    |a| {
                        a.status.set_text(t(
                            "Проект добавлен в наблюдение. Это не оформляет подписку.",
                            "Project is being watched. This does not subscribe to the item.",
                        ))
                    },
                );
            }
        });
    }
}
pub(super) struct Downloads {
    pub page: gtk::Box,
    environment: gtk::Label,
    rows: gtk::Box,
    recheck: gtk::Button,
    client: gtk::Button,
}
impl Downloads {
    pub fn new() -> Self {
        let page = gtk::Box::new(gtk::Orientation::Vertical, 8);
        let environment = note("");
        page.append(&environment);
        page.append(&note(t("Наблюдение проверяет наличие project.json в библиотеке Steam каждые 8 секунд, пока окно открыто. Наличие файла не подтверждает целостность загрузки. Скорость, размер очереди и пауза доступны в клиенте Steam.","While this window is open, Mosaic checks every eight seconds for project.json in the Steam library. A manifest is not proof of a complete download. Steam manages transfer speed, queue and pause.")));
        let bar = actions();
        let recheck = action(t("Проверить сейчас", "Check now"));
        let client = action(t("Загрузки клиента Steam", "Steam client downloads"));
        add(&bar, &recheck);
        add(&bar, &client);
        page.append(&bar);
        let rows = gtk::Box::new(gtk::Orientation::Vertical, 8);
        page.append(&scroller(&rows));
        Self {
            page,
            environment,
            rows,
            recheck,
            client,
        }
    }
    pub fn bind(&self, app: &Rc<App>) {
        let weak = Rc::downgrade(app);
        self.recheck.connect_clicked(move |_| {
            if let Some(a) = weak.upgrade() {
                a.refresh();
            }
        });
        let st = app.status.clone();
        self.client
            .connect_clicked(move |b| uri(b, "steam://open/downloads".into(), &st));
    }
    pub fn render(&self, app: &Rc<App>) {
        while let Some(c) = self.rows.first_child() {
            self.rows.remove(&c);
        }
        let info = app.info.borrow();
        self.environment.set_text(&format!(
            "{} · {}",
            if info.installation {
                t(
                    "Найден манифест установки Wallpaper Engine",
                    "Wallpaper Engine installation manifest found",
                )
            } else {
                t(
                    "Манифест Wallpaper Engine не найден",
                    "No Wallpaper Engine installation manifest found",
                )
            },
            t(
                "Лицензия и аккаунт: не проверены",
                "License and account: not verified"
            )
        ));
        self.client
            .set_sensitive(gio::AppInfo::default_for_uri_scheme("steam").is_some());
        let index = app.state.borrow();
        if index.watched.is_empty() {
            self.rows.append(&note(t(
                "Список наблюдения пуст. Выберите проект на вкладке Workshop.",
                "No watched items. Look up an item on the Workshop tab.",
            )));
        }
        for (&id, title) in &index.watched {
            let row = gtk::Box::new(gtk::Orientation::Vertical, 3);
            row.add_css_class("mosaic-card");
            pad(&row, 8);
            let name = note(&format!("{title} · #{id}"));
            name.add_css_class("heading");
            row.append(&name);
            row.append(&note(if info.installed.contains(&id) {
                t(
                    "Манифест найден в библиотеке Steam",
                    "Project manifest found in Steam library",
                )
            } else {
                t(
                    "Ожидается локальный манифест · ход загрузки неизвестен",
                    "Waiting for local manifest · download progress unknown",
                )
            }));
            if let Some(r) = info.records.get(&id) {
                if let Some(n) = r.installed_bytes {
                    row.append(&note(&format!(
                        "{}: {}",
                        t(
                            "Установленный объём по записи Steam",
                            "Installed size recorded by Steam"
                        ),
                        glib::format_size(n)
                    )));
                }
                if r.update_known() {
                    row.append(&note(t("В локальном каталоге Steam указана другая редакция. Проверьте обновления в клиенте.","Steam's local catalog lists a different revision. Check the client for updates.")));
                }
            }
            if let Some(when) = index
                .observed
                .get(&id)
                .and_then(|&sec| i64::try_from(sec).ok())
                .and_then(|v| glib::DateTime::from_unix_local(v).ok())
                .and_then(|d| d.format("%Y-%m-%d %H:%M").ok())
            {
                row.append(&note(&format!(
                    "{}: {when}",
                    t("Впервые обнаружен локально", "First observed locally")
                )));
            }
            let bar = actions();
            let open = action(t("Открыть Steam", "Open in Steam"));
            let st = app.status.clone();
            open.connect_clicked(move |b| uri(b, workshop::item_url(id), &st));
            let remove = action(t("Прекратить наблюдение", "Stop watching"));
            let weak = Rc::downgrade(app);
            remove.connect_clicked(move |_| {
                if let Some(a) = weak.upgrade() {
                    a.edit(
                        move |s| {
                            s.watched.remove(&id);
                            s.observed.remove(&id);
                            Ok(())
                        },
                        |_| (),
                    );
                }
            });
            add(&bar, &open);
            add(&bar, &remove);
            row.append(&bar);
            self.rows.append(&row);
        }
    }
}
