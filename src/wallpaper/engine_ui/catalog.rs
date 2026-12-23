use super::super::{engine::ProjectKind, ui::pick_file};
use super::catalog_actions::{delete_managed, named_collection, trust};
use super::*;
use std::collections::BTreeSet;
pub(super) fn kind(k: &str) -> &str {
    match k {
        "image" => t("Изображение", "Image"),
        "video" => t("Видео", "Video"),
        "scene" => t("Сцена", "Scene"),
        "web" => t("Веб-проект", "Web project"),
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
    inspector: gtk::Box,
    primary: gtk::Box,
    details_toggle: gtk::ToggleButton,
    poster: gtk::Picture,
    last_poster: RefCell<Option<(PathBuf, bool)>>,
    choose: gtk::Button,
    fav: gtk::Button,
    properties: gtk::Button,
    trust: gtk::Button,
    collections: gtk::Button,
    collection_picker: gtk::DropDown,
    collection_names: RefCell<Vec<String>>,
    delete_copy: gtk::Button,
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
            t("Есть новая редакция в Steam", "Update recorded by Steam"),
            t("Мои коллекции", "My collections"),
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
        let collection_picker = gtk::DropDown::from_strings(&[]);
        collection_picker.set_visible(false);
        page.append(&collection_picker);
        let rows = gio::ListStore::new::<glib::BoxedAnyObject>();
        let selection = gtk::MultiSelection::new(Some(rows.clone()));
        let grid = gtk::GridView::new(Some(selection.clone()), Some(super::thumbs::factory()));
        grid.set_min_columns(1);
        grid.set_max_columns(4);
        grid.set_enable_rubberband(true);
        let details_toggle = gtk::ToggleButton::with_label(t("Сведения", "Details"));
        details_toggle.set_active(true);
        add(&bar, &details_toggle);
        let panes = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        panes.set_vexpand(true);
        page.append(&panes);
        let primary = gtk::Box::new(gtk::Orientation::Vertical, 4);
        primary.set_hexpand(true);
        panes.append(&primary);
        primary.append(&scroller(&grid));
        let summary = note("");
        primary.append(&summary);
        let inspector = gtk::Box::new(gtk::Orientation::Vertical, 5);
        inspector.add_css_class("mosaic-card");
        inspector.set_width_request(225);
        panes.append(&inspector);
        let inside = gtk::Box::new(gtk::Orientation::Vertical, 6);
        pad(&inside, 8);
        inspector.append(&scroller(&inside));
        let poster = gtk::Picture::builder()
            .content_fit(gtk::ContentFit::Contain)
            .can_shrink(true)
            .height_request(120)
            .build();
        inside.append(&poster);
        let detail = note(t(
            "Выберите обои, чтобы увидеть сведения.",
            "Select a wallpaper to view details.",
        ));
        inside.append(&detail);
        let toolbar = actions();
        let choose = action(t("Выбрать обои", "Select wallpaper"));
        let fav = action(t("В избранное", "Add to favorites"));
        let open = action(t("Открыть папку", "Open folder"));
        let remove = action(t("Убрать из библиотеки", "Remove reference"));
        let trust = action(t("Доступ Web-проекта…", "Web project permission…"));
        let properties = action(t("Свойства проекта…", "Project properties…"));
        let collections = action(t("В коллекцию…", "Organize collection…"));
        let delete_copy = action(t("Удалить личную копию…", "Delete managed copy…"));
        for b in [
            &choose,
            &properties,
            &trust,
            &fav,
            &collections,
            &open,
            &remove,
            &delete_copy,
        ] {
            b.set_sensitive(false);
            add(&toolbar, b);
        }
        inside.append(&toolbar);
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
            inspector,
            primary,
            details_toggle,
            poster,
            last_poster: Default::default(),
            choose,
            properties,
            trust,
            collections,
            collection_picker,
            collection_names: Default::default(),
            delete_copy,
            fav,
            remove,
            open,
            import,
            refresh,
            zoom,
            last: Default::default(),
        }
    }
    pub(super) fn selected(&self) -> Vec<Entry> {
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
        self.trust.set_sensitive(
            only.is_some_and(|e| e.project.as_ref().is_ok_and(|p| p.kind == ProjectKind::Web)),
        );

        self.properties.set_sensitive(only.is_some_and(|e| {
            e.properties > 0
                && e.project
                    .as_ref()
                    .is_ok_and(|p| matches!(p.kind, ProjectKind::Web | ProjectKind::Scene))
        }));

        self.open
            .set_sensitive(only.is_some_and(|e| e.path.parent().is_some()));
        self.collections.set_sensitive(first.is_some());
        self.delete_copy
            .set_sensitive(only.is_some_and(|e| state.managed.contains(&e.path)));
        self.remove.set_sensitive(
            first.is_some()
                && selected
                    .iter()
                    .all(|e| state.imports.contains(&e.path) && !state.managed.contains(&e.path)),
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
                    if e.project
                        .as_ref()
                        .is_ok_and(|p| matches!(p.kind, ProjectKind::Web | ProjectKind::Scene))
                    {
                        t("доступны в редакторе", "available in the editor")
                    } else {
                        t(
                            "не применяются к эскизу",
                            "cannot be applied to a still preview",
                        )
                    }
                ));
            }
            if !e.tags.is_empty() {
                fields.push(e.tags.join(", "));
            }
            if let Err(msg) = &e.project {
                fields.push(msg.clone());
            }
            if !e.creator.is_empty() {
                fields.push(format!("{}: {}", t("Автор", "Author"), e.creator));
            }
            if !e.description.is_empty() {
                fields.push(e.description.clone());
            }
            if let Some(reason) = &e.diagnostic {
                fields.push(format!(
                    "{}: {reason}",
                    t("Доступен только эскиз", "Poster only")
                ));
            }
            fields.join("\n")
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
        let has = first.is_some();
        self.details_toggle.set_sensitive(has);
        self.adapt();
        let image = only.and_then(|e| {
            e.preview.clone().map(|p| (p, false)).or_else(|| {
                e.project
                    .as_ref()
                    .ok()
                    .filter(|p| p.kind == ProjectKind::Video)
                    .map(|p| (p.source.clone(), true))
            })
        });
        self.poster
            .set_alternative_text(only.map(|e| e.title.as_str()));
        if *self.last_poster.borrow() != image {
            self.last_poster.replace(image.clone());
            self.poster.set_paintable(gtk::gdk::Paintable::NONE);
            self.poster.set_visible(false);
            if let Some((path, is_video)) = image {
                let visible = self.poster.downgrade();
                let requested = path.clone();
                // Per-widget identity: never attach a late thumbnail to another selected project.
                let uri = gio::File::for_path(&path).uri().to_string();
                self.poster.set_tooltip_text(Some(&uri));
                glib::spawn_future_local(async move {
                    let res = gio::spawn_blocking(move || {
                        let _limit = super::super::ui::DECODER
                            .lock()
                            .unwrap_or_else(|e| e.into_inner());
                        if is_video {
                            super::super::video::Clip::prepare(
                                requested,
                                1,
                                false,
                                super::super::video::Quality::Preview,
                            )
                            .map(|(_, f)| f)
                        } else {
                            super::super::decode_preview(&requested)
                        }
                    })
                    .await;
                    if let (Ok(Ok(frame)), Some(pic)) = (res, visible.upgrade())
                        && pic.tooltip_text().as_deref() == Some(&uri)
                    {
                        pic.set_paintable(Some(&super::super::ui::texture(frame)));
                        pic.set_visible(true);
                    }
                });
            } else {
                self.poster.set_tooltip_text(None);
            }
        }
    }
    fn adapt(&self) {
        let shown = self.details_toggle.is_active() && self.details_toggle.is_sensitive();
        let narrow = self.page.width() > 0 && self.page.width() < 650;
        self.inspector.set_visible(shown);
        self.primary.set_visible(!shown || !narrow);
        self.inspector.set_hexpand(narrow);
    }
    pub fn render(&self, app: &App) {
        let query = self.search.text().trim().to_lowercase();
        let scope = self.section.selected();
        let idx = app.state.borrow();
        let names = idx.collections.keys().cloned().collect::<Vec<_>>();
        if *self.collection_names.borrow() != names {
            self.collection_names.replace(names.clone());
            let labels = names.iter().map(String::as_str).collect::<Vec<_>>();
            self.collection_picker
                .set_model(Some(&gtk::StringList::new(&labels)));
        }
        self.collection_picker.set_visible(scope == 6);
        let picked = names
            .get(self.collection_picker.selected() as usize)
            .and_then(|n| idx.collections.get(n));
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
                    6 => picked.is_some_and(|v| v.contains(&e.path)),
                    5 => e
                        .workshop
                        .and_then(|id| app.info.borrow().records.get(&id).map(|r| r.update_known()))
                        .unwrap_or(false),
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
        let group = gio::SimpleActionGroup::new();
        for (id, b) in [
            ("choose", &self.choose),
            ("favorite", &self.fav),
            ("collection", &self.collections),
            ("properties", &self.properties),
            ("folder", &self.open),
            ("remove", &self.remove),
            ("delete", &self.delete_copy),
        ] {
            let action = gio::SimpleAction::new(id, None);
            action.set_enabled(b.is_sensitive());
            let act = action.downgrade();
            b.connect_sensitive_notify(move |b| {
                if let Some(action) = act.upgrade() {
                    action.set_enabled(b.is_sensitive())
                }
            });
            let button = b.downgrade();
            action.connect_activate(move |_, _| {
                if let Some(b) = button.upgrade().filter(|b| b.is_sensitive()) {
                    b.emit_clicked()
                }
            });
            group.add_action(&action);
        }
        self.grid.insert_action_group("wall", Some(&group));
        let key = gtk::EventControllerKey::new();
        let grid = self.grid.downgrade();
        key.connect_key_pressed(move |_, key, _, mods| {
            if (key == gtk::gdk::Key::Menu
                || (key == gtk::gdk::Key::F10 && mods.contains(gtk::gdk::ModifierType::SHIFT_MASK)))
                && let Some(grid) = grid.upgrade()
            {
                let x = f64::from(grid.width()) / 2.;
                super::catalog_actions::context(&grid.upcast(), x, 30.);
                glib::Propagation::Stop
            } else {
                glib::Propagation::Proceed
            }
        });
        self.grid.add_controller(key);
        self.details_toggle.connect_toggled(move |_| {
            if let Some(a) = weak.upgrade() {
                a.catalog.adapt();
            }
        });
        if let Some(w) = app.window.upgrade() {
            let weak = Rc::downgrade(app);
            w.connect_default_width_notify(move |_| {
                if let Some(a) = weak.upgrade() {
                    a.catalog.adapt();
                }
            });
        }
        let weak = Rc::downgrade(app);
        self.trust.connect_clicked(move |_| {
            if let Some(app) = weak.upgrade()
                && let Some(entry) = app.catalog.selected().into_iter().next()
            {
                trust(&app, entry.path);
            }
        });
        let weak = Rc::downgrade(app);
        self.collections.connect_clicked(move |_| {
            if let Some(app) = weak.upgrade() {
                named_collection(&app);
            }
        });
        let weak = Rc::downgrade(app);
        self.delete_copy.connect_clicked(move |_| {
            if let Some(app) = weak.upgrade() {
                delete_managed(&app);
            }
        });
        let weak = Rc::downgrade(app);
        self.properties.connect_clicked(move |_| {
            if let Some(app) = weak.upgrade()
                && let Some(parent) = app.window.upgrade()
                && let Some(entry) = app.catalog.selected().first()
            {
                super::properties::open(
                    &parent,
                    entry.path.clone(),
                    app.output.clone(),
                    &app.outputs,
                );
            }
        });
        let weak = Rc::downgrade(app);
        self.search.connect_search_changed(move |_| {
            if let Some(a) = weak.upgrade() {
                a.catalog.render(&a);
            }
        });
        for option in [&self.sort, &self.section, &self.collection_picker] {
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
                        "json", "avif", "png", "apng", "gif", "jpg", "jpeg", "webp", "mp4", "m4v",
                        "mov", "mkv", "webm",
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
                                for c in s.collections.values_mut() {
                                    c.remove(&e.path);
                                }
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
