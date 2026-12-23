use super::super::{engine::ProjectKind, ui::pick_file};
use super::*;
use std::collections::BTreeSet;
pub(super) fn kind(k: &str) -> &str {
    match k {
        "image" => t("Изображение", "Image"),
        "video" => t("Видео", "Video"),
        "scene" => t("Сцена · только эскиз", "Scene · preview only"),
        "web" => t("Веб · только эскиз", "Web · preview only"),
        "application" => t("Приложение · не запускается", "Application · blocked"),
        "unavailable" => t("Недоступно", "Unavailable"),
        _ => t("Неподдерживаемый тип", "Unsupported type"),
    }
}
pub(super) struct Widgets {
    pub page: gtk::Box,
    rows: gio::ListStore,
    selection: gtk::MultiSelection,
    grid: gtk::GridView,
    search: gtk::SearchEntry,
    section: gtk::DropDown,
    sort: gtk::DropDown,
    last: RefCell<Vec<Entry>>,
    summary: gtk::Label,
    detail: gtk::Label,
    choose: gtk::Button,
    fav: gtk::Button,
    remove: gtk::Button,
    open: gtk::Button,
    import: gtk::Button,
    refresh: gtk::Button,
    zoom: gtk::Button,
}
impl Widgets {
    pub fn new() -> Self {
        let page = gtk::Box::new(gtk::Orientation::Vertical, 7);
        let search = gtk::SearchEntry::new();
        search.set_placeholder_text(Some(t(
            "Название, тег или ID Workshop",
            "Title, tag or Workshop ID",
        )));
        page.append(&search);
        let section = gtk::DropDown::from_strings(&[
            t("Все обои", "All wallpapers"),
            "Steam Workshop",
            t("Локальные", "Local"),
            t("Избранное", "Favorites"),
            t("Недавно выбранные", "Recently selected"),
        ]);
        let sort = gtk::DropDown::from_strings(&[
            t("По названию", "By name"),
            t("По размеру файла", "By media size"),
            t("По типу", "By type"),
        ]);
        let bar = actions();
        let import = action(t("Добавить файл…", "Add file…"));
        let refresh = action(t("Обновить", "Refresh"));
        let zoom = action(t("Крупнее / мельче", "Larger / smaller"));
        add(&bar, &section);
        add(&bar, &sort);
        add(&bar, &import);
        add(&bar, &refresh);
        add(&bar, &zoom);
        page.append(&bar);
        let rows = gio::ListStore::new::<glib::BoxedAnyObject>();
        let selection = gtk::MultiSelection::new(Some(rows.clone()));
        let grid = gtk::GridView::new(Some(selection.clone()), Some(super::thumbs::factory()));
        grid.set_min_columns(1);
        grid.set_max_columns(4);
        grid.set_enable_rubberband(true);
        page.append(&scroller(&grid));
        let summary = note("");
        page.append(&summary);
        let detail = note(t(
            "Выберите обои, чтобы увидеть сведения.",
            "Select a wallpaper to view details.",
        ));
        page.append(&detail);
        let toolbar = actions();
        let choose = action(t("Выбрать обои", "Select wallpaper"));
        let fav = action(t("В избранное", "Add to favorites"));
        let open = action(t("Открыть папку", "Open folder"));
        let remove = action(t("Убрать из библиотеки", "Remove reference"));
        for b in [&choose, &fav, &open, &remove] {
            b.set_sensitive(false);
            add(&toolbar, b);
        }
        page.append(&toolbar);
        Self {
            page,
            rows,
            selection,
            grid,
            search,
            section,
            sort,
            summary,
            detail,
            choose,
            fav,
            remove,
            open,
            import,
            refresh,
            zoom,
            last: Default::default(),
        }
    }
    fn selected(&self) -> Vec<Entry> {
        (0..self.rows.n_items())
            .filter(|&i| self.selection.is_selected(i))
            .filter_map(|i| self.rows.item(i).and_downcast::<glib::BoxedAnyObject>())
            .map(|r| r.borrow::<Entry>().clone())
            .collect()
    }
    fn show_selection(&self, app: &App) {
        let selected = self.selected();
        let state = app.state.borrow();
        let first = selected.first();
        let only = first.filter(|_| selected.len() == 1);
        let allfav =
            !selected.is_empty() && selected.iter().all(|e| state.favorites.contains(&e.path));
        self.fav.set_label(if allfav {
            t("Из избранного", "Remove from favorites")
        } else {
            t("В избранное", "Add to favorites")
        });
        self.fav.set_sensitive(first.is_some());
        self.open
            .set_sensitive(only.is_some_and(|e| e.path.parent().is_some()));
        self.remove.set_sensitive(
            first.is_some() && selected.iter().all(|e| state.imports.contains(&e.path)),
        );
        self.choose
            .set_sensitive(only.is_some_and(|e| e.project.is_ok()));
        self.choose.set_label(
            if only.is_some_and(|e| {
                matches!(
                    e.project.as_ref().map(|p| p.kind),
                    Ok(ProjectKind::ScenePreview | ProjectKind::WebPreview)
                )
            }) {
                t("Выбрать только эскиз", "Select still preview only")
            } else {
                t("Выбрать обои", "Select wallpaper")
            },
        );
        let d = if let Some(e) = only {
            let mut fields = vec![e.title.clone(), kind(&e.kind).into()];
            if let Some(id) = e.workshop {
                fields.push(format!("Workshop #{id}"));
            }
            if let Some(b) = e.bytes {
                fields.push(format!(
                    "{}: {}",
                    t("Медиафайл", "Media file"),
                    glib::format_size(b)
                ));
            }
            if e.properties > 0 {
                fields.push(format!(
                    "{}: {} · {}",
                    t("Свойства проекта", "Project properties"),
                    e.properties,
                    t(
                        "не применяются этим проигрывателем",
                        "not applied by this player"
                    )
                ));
            }
            if !e.tags.is_empty() {
                fields.push(e.tags.join(", "));
            }
            if let Err(msg) = &e.project {
                fields.push(msg.clone());
            }
            fields.join(" · ")
        } else if first.is_some() {
            format!("{}: {}", t("Выбрано", "Selected"), selected.len())
        } else {
            t(
                "Выберите обои, чтобы увидеть сведения.",
                "Select a wallpaper to view details.",
            )
            .into()
        };
        self.detail.set_text(&d);
    }
    pub fn render(&self, app: &App) {
        let query = self.search.text().trim().to_lowercase();
        let scope = self.section.selected();
        let idx = app.state.borrow();
        let mut list: Vec<Entry> = app
            .source
            .borrow()
            .iter()
            .filter(|e| {
                let in_scope = match scope {
                    1 => e.workshop.is_some(),
                    2 => e.workshop.is_none(),
                    3 => idx.favorites.contains(&e.path),
                    4 => idx.recent.contains(&e.path),
                    _ => true,
                };
                in_scope
                    && (query.is_empty()
                        || e.title.to_lowercase().contains(&query)
                        || e.tags.iter().any(|tag| tag.to_lowercase().contains(&query))
                        || e.workshop.is_some_and(|id| id.to_string().contains(&query)))
            })
            .cloned()
            .collect();
        match self.sort.selected() {
            1 => list.sort_by_key(|e| std::cmp::Reverse(e.bytes)),
            2 => list.sort_by_key(|e| e.kind.clone()),
            _ if scope == 4 => list.sort_by_key(|e| idx.recent.iter().position(|p| p == &e.path)),
            _ => (),
        }
        let count = list.len();
        drop(idx);
        if *self.last.borrow() != list {
            let selected: BTreeSet<_> = self.selected().into_iter().map(|e| e.path).collect();
            let items: Vec<_> = list
                .iter()
                .cloned()
                .map(glib::BoxedAnyObject::new)
                .collect();
            self.rows.splice(0, self.rows.n_items(), &items);
            for (i, e) in list.iter().enumerate() {
                if selected.contains(&e.path) {
                    self.selection.select_item(i as u32, false);
                }
            }
            self.last.replace(list);
        }
        let info = app.info.borrow();
        self.summary.set_text(&format!(
            "{}: {} · {}: {}{}",
            t("Найдено", "Matches"),
            count,
            t("Библиотеки Steam", "Steam libraries"),
            info.libraries,
            if info.capped {
                t(" · достигнут предел сканирования", " · scan limit reached")
            } else {
                ""
            }
        ));
        self.show_selection(app);
    }
    pub fn bind(&self, app: &Rc<App>) {
        let weak = Rc::downgrade(app);
        self.search.connect_search_changed(move |_| {
            if let Some(a) = weak.upgrade() {
                a.catalog.render(&a);
            }
        });
        for option in [&self.sort, &self.section] {
            let weak = Rc::downgrade(app);
            option.connect_selected_notify(move |_| {
                if let Some(a) = weak.upgrade() {
                    a.catalog.render(&a);
                }
            });
        }
        let weak = Rc::downgrade(app);
        self.selection.connect_selection_changed(move |_, _, _| {
            if let Some(a) = weak.upgrade() {
                a.catalog.show_selection(&a);
            }
        });
        let weak = Rc::downgrade(app);
        self.refresh.connect_clicked(move |_| {
            if let Some(a) = weak.upgrade() {
                a.refresh();
            }
        });
        let g = self.grid.downgrade();
        self.zoom.connect_clicked(move |_| {
            if let Some(g) = g.upgrade() {
                g.set_max_columns(if g.max_columns() == 4 { 2 } else { 4 });
            }
        });
        let weak = Rc::downgrade(app);
        self.import.connect_clicked(move |b| {
            let weak = weak.clone();
            let anchor = b.clone().upcast();
            glib::spawn_future_local(async move {
                let result = pick_file(
                    anchor,
                    t(
                        "Добавить медиафайл или project.json",
                        "Add media or project.json",
                    ),
                    t("Обои", "Wallpapers"),
                    &[
                        "json", "png", "apng", "gif", "jpg", "jpeg", "webp", "mp4", "m4v", "mov",
                        "mkv", "webm",
                    ],
                )
                .await;
                let Some(a) = weak.upgrade() else { return };
                match result {
                    Ok(Some(path)) => a.edit(
                        move |s| {
                            let e = library::inspect(&path, None)?;
                            if let Err(error) = &e.project {
                                return Err(io::Error::other(error.clone()));
                            }
                            s.imports.insert(e.path);
                            Ok(())
                        },
                        |a| {
                            a.status.set_text(t(
                                "Ссылка добавлена. Исходный файл не изменён.",
                                "Reference added. The original file was not changed.",
                            ))
                        },
                    ),
                    Err(e) => a.status.set_text(&e),
                    Ok(None) => (),
                }
            });
        });
        let weak = Rc::downgrade(app);
        self.fav.connect_clicked(move |_| {
            if let Some(a) = weak.upgrade() {
                let list = a.catalog.selected();
                let all = list
                    .iter()
                    .all(|e| a.state.borrow().favorites.contains(&e.path));
                a.edit(
                    move |s| {
                        for e in list {
                            if all {
                                s.favorites.remove(&e.path);
                            } else {
                                s.favorites.insert(e.path);
                            }
                        }
                        Ok(())
                    },
                    |_| (),
                );
            }
        });
        let weak = Rc::downgrade(app);
        self.remove.connect_clicked(move |_| {
            if let Some(a) = weak.upgrade() {
                let list = a.catalog.selected();
                a.edit(
                    move |s| {
                        for e in list {
                            if s.imports.remove(&e.path) {
                                s.favorites.remove(&e.path);
                                s.recent.retain(|p| p != &e.path);
                            }
                        }
                        Ok(())
                    },
                    |a| {
                        a.status.set_text(t(
                            "Ссылка удалена. Файлы сохранены.",
                            "Reference removed. Files were kept.",
                        ))
                    },
                );
            }
        });
        let weak = Rc::downgrade(app);
        self.open.connect_clicked(move |b| {
            if let Some(a) = weak.upgrade()
                && let Some(e) = a.catalog.selected().first()
                && let Some(dir) = e.path.parent()
            {
                uri(b, gio::File::for_path(dir).uri().to_string(), &a.status);
            }
        });
        let weak = Rc::downgrade(app);
        self.choose.connect_clicked(move |_| {
            if let Some(a) = weak.upgrade()
                && let Some(e) = a.catalog.selected().first().cloned()
                && let Ok(p) = e.project
            {
                a.edit(
                    move |s| {
                        s.record_selection(e.path);
                        Ok(())
                    },
                    move |a| {
                        (a.select)(p);
                        if let Some(w) = a.window.upgrade() {
                            w.close();
                        }
                    },
                );
            }
        });
    }
}
