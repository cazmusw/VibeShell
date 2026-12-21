use super::*;

impl Wallpapers {
    pub(crate) fn page(self: &Rc<Self>, initial: &gdk::Monitor) -> gtk::Box {
        let root = gtk::Box::new(gtk::Orientation::Vertical, 12);
        let columns = gtk::Box::new(gtk::Orientation::Horizontal, 12);
        columns.set_vexpand(true);
        let body = gtk::Box::new(gtk::Orientation::Vertical, 12);
        body.set_margin_end(6);
        let scroll = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .overlay_scrolling(false)
            .hexpand(true)
            .child(&body)
            .build();
        let names = gtk::StringList::new(&[]);
        for name in self
            .monitors
            .borrow()
            .iter()
            .filter_map(gdk::Monitor::connector)
        {
            names.append(&name);
        }
        let monitor = gtk::DropDown::new(Some(names.clone()), gtk::Expression::NONE);
        if let Some(name) = initial.connector()
            && let Some(index) =
                (0..names.n_items()).find(|&index| names.string(index).as_ref() == Some(&name))
        {
            monitor.set_selected(index);
        }
        let fit = gtk::DropDown::from_strings(&["Заполнить", "Вписать", "Растянуть"]);
        let fps = slider(1., 24., "кадр/с");
        let dim = slider(0., 100., "%");
        let quality = gtk::Switch::new();
        let pause = gtk::Switch::new();
        let preview = Preview::new();
        let color = gtk::Entry::builder().width_chars(8).max_length(7).build();
        color.set_placeholder_text(Some("#1e1e2e"));
        let choose = gtk::Button::with_label("Выбрать файл…");
        let loop_video = gtk::Switch::new();
        let clear = gtk::Button::with_label("Только цвет");
        let selected = gtk::Label::new(None);
        selected.add_css_class("wallpaper-source");
        selected.set_ellipsize(gtk::pango::EllipsizeMode::Middle);
        selected.set_xalign(0.);
        let apply = gtk::Button::with_label("Применить");
        apply.add_css_class("wallpaper-apply");
        let reset = gtk::Button::with_label("Вернуть системный фон");
        let status = gtk::Label::new(None);
        status.set_xalign(0.);
        status.set_wrap(true);
        let source_file = Rc::new(RefCell::new(None::<PathBuf>));
        let dirty = Rc::new(Cell::new(false));

        root.append(&row("Монитор", None, &monitor));
        let card = gtk::Box::new(gtk::Orientation::Vertical, 9);
        card.add_css_class("wallpaper-settings-card");
        card.set_valign(gtk::Align::Start);
        card.set_width_request(225);
        card.append(&preview.widget);
        card.append(&selected);
        let source = gtk::Box::new(gtk::Orientation::Vertical, 6);
        source.append(&choose);
        let engine = crate::wallpaper::engine_ui::button(&monitor, &status, {
            let source_file = source_file.clone();
            let selected = selected.clone();
            let status = status.clone();
            let preview = preview.clone();
            move |project| {
                selected.set_text(&format!("{} · {}", project.title, project.kind.label()));
                preview.set_source(Some(&project.source));
                source_file.replace(Some(project.source));
                status.set_text("");
            }
        });
        source.append(&engine);
        source.append(&clear);
        card.append(&source);
        columns.append(&card);
        columns.append(&scroll);
        root.append(&columns);

        let appearance = section("Оформление");
        appearance.append(&slider_row("Затемнение", &dim));
        appearance.append(&row("Подгонка", None, &fit));
        appearance.append(&row("Цвет фона", None, &color));
        body.append(&appearance);

        let playback = section("Анимация");
        playback.append(&slider_row("Частота кадров", &fps));
        playback.append(&row(
            "Высокое качество видео",
            Some("До 1920 × 1080 с учётом пропорций исходника"),
            &quality,
        ));
        playback.append(&row("Зацикливать видео", None, &loop_video));
        playback.append(&row(
            "Пауза на всех мониторах",
            Some("При полноэкранном окне или игре"),
            &pause,
        ));
        body.append(&playback);

        color.connect_changed({
            let preview = preview.clone();
            move |entry| {
                if let Some(rgb) = parse_color(&entry.text()) {
                    preview.set_color(rgb);
                }
            }
        });
        fit.connect_selected_notify({
            let picture = preview.picture.clone();
            move |selection| picture.set_content_fit(content_fit(selected_fit(selection)))
        });
        dim.connect_value_changed({
            let shade = preview.shade.clone();
            move |scale| shade.set_opacity(scale.value() / 100.)
        });

        let actions = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        actions.append(&apply);
        actions.append(&reset);
        root.append(&actions);
        root.append(&status);

        let refresh = {
            let wallpapers = Rc::downgrade(self);
            let names = names.clone();
            let fit = fit.clone();
            let fps = fps.clone();
            let dim = dim.clone();
            let quality = quality.clone();
            let pause = pause.clone();
            let loop_video = loop_video.clone();
            let color = color.clone();
            let source_file = source_file.clone();
            let selected = selected.clone();
            let reset = reset.downgrade();
            let status = status.clone();
            let preview = preview.clone();
            move |index| {
                let Some(wallpapers) = wallpapers.upgrade() else {
                    return;
                };
                let settings = wallpapers.settings.borrow();
                let preference = names
                    .string(index)
                    .and_then(|name| settings.outputs.get(name.as_str()));
                if let Some(reset) = reset.upgrade() {
                    reset.set_sensitive(preference.is_some() && !wallpapers.path.is_symlink());
                }
                let value = preference.cloned().unwrap_or_default();
                let [r, g, b] = value.color;
                color.set_text(&format!("#{r:02x}{g:02x}{b:02x}"));
                fit.set_selected(match value.fit {
                    Fit::Cover => 0,
                    Fit::Contain => 1,
                    Fit::Fill => 2,
                });
                fps.set_value(f64::from(value.fps));
                dim.set_value(f64::from(value.dim.min(100)));
                quality.set_active(value.high_quality);
                pause.set_active(value.pause_for_fullscreen_elsewhere);
                loop_video.set_active(value.loop_video);
                show_source(&selected, selected_path(&value));
                preview.set_source(selected_path(&value).map(PathBuf::as_path));
                source_file.replace(value.video.or(value.image));
                status.set_text("");
            }
        };
        refresh(monitor.selected());
        monitor.connect_selected_notify({
            let refresh = refresh.clone();
            move |monitor| refresh(monitor.selected())
        });
        choose.connect_clicked({
            let source_file = source_file.clone();
            let selected = selected.clone();
            let monitor = monitor.clone();
            let status = status.clone();
            let preview = preview.clone();
            move |button| {
                let source_file = source_file.clone();
                let selected = selected.clone();
                let monitor = monitor.clone();
                let status = status.clone();
                let preview = preview.clone();
                let index = monitor.selected();
                let anchor = button.clone().upcast();
                glib::spawn_future_local(async move {
                    match pick_file(
                        anchor,
                        "Выберите обои",
                        "Изображения и видео",
                        &[
                            "gif", "jpg", "jpeg", "png", "apng", "webp", "mp4", "m4v", "mov",
                            "mkv", "webm",
                        ],
                    )
                    .await
                    {
                        Ok(Some(path)) if monitor.selected() == index => {
                            show_source(&selected, Some(&path));
                            preview.set_source(Some(&path));
                            source_file.replace(Some(path));
                            status.set_text("");
                        }
                        Err(error) => status.set_text(&error),
                        _ => {}
                    }
                });
            }
        });
        clear.connect_clicked({
            let source_file = source_file.clone();
            let selected = selected.clone();
            let preview = preview.clone();
            move |_| {
                source_file.replace(None);
                show_source(&selected, None);
                preview.set_source(None);
            }
        });
        for (button, remove) in [(apply, false), (reset, true)] {
            if self.path.is_symlink() || names.n_items() == 0 {
                button.set_sensitive(false);
            }
            let context = Rc::downgrade(self);
            let names = names.clone();
            let monitor = monitor.clone();
            let dirty = dirty.clone();
            let color = color.clone();
            let fit = fit.clone();
            let fps = fps.clone();
            let dim = dim.clone();
            let quality = quality.clone();
            let pause = pause.clone();
            let columns = columns.downgrade();
            let loop_video = loop_video.clone();
            let source_file = source_file.clone();
            let status = status.clone();
            let refresh = refresh.clone();
            button.connect_clicked(move |_| {
                let (Some(context), Some(name)) =
                    (context.upgrade(), names.string(monitor.selected()))
                else {
                    return;
                };
                if dirty.replace(true) {
                    return;
                }
                let value = if remove {
                    None
                } else {
                    let Some(rgb) = parse_color(&color.text()) else {
                        dirty.set(false);
                        status.set_text("Введите цвет в формате #RRGGBB.");
                        return;
                    };
                    let file = source_file.borrow().clone();
                    let video = file.as_deref().is_some_and(is_video);
                    let (image, video) = if video { (None, file) } else { (file, None) };
                    Some(Preference {
                        color: rgb,
                        image,
                        video,
                        loop_video: loop_video.is_active(),
                        fit: selected_fit(&fit),
                        fps: fps.value().round() as u32,
                        dim: dim.value().round() as u8,
                        high_quality: quality.is_active(),
                        pause_for_fullscreen_elsewhere: pause.is_active(),
                    })
                };
                status.set_text("Применение обоев…");
                let (monitor, status, dirty, refresh) = (
                    monitor.clone(),
                    status.clone(),
                    dirty.clone(),
                    refresh.clone(),
                );
                let index = monitor.selected();
                monitor.set_sensitive(false);
                let columns = columns.clone();
                if let Some(columns) = columns.upgrade() {
                    columns.set_sensitive(false);
                }
                glib::spawn_future_local(async move {
                    let result = context.save(name.to_string(), value).await;
                    dirty.set(false);
                    monitor.set_sensitive(true);
                    if let Some(columns) = columns.upgrade() {
                        columns.set_sensitive(true);
                    }
                    match result {
                        Ok(()) => {
                            refresh(index);
                            status.set_text("Обои сохранены");
                        }
                        Err(error) => {
                            diagnostics::event("shell", "wallpaper_apply_failed", 1);
                            status.set_text(&format!("Не удалось применить обои. {error}"));
                        }
                    }
                });
            });
        }
        root
    }
}

fn section(title: &str) -> gtk::Box {
    let content = gtk::Box::new(gtk::Orientation::Vertical, 8);
    content.add_css_class("wallpaper-settings-card");
    let heading = gtk::Label::builder().label(title).xalign(0.).build();
    heading.add_css_class("wallpaper-source");
    content.append(&heading);
    content
}

fn row(title: &str, description: Option<&str>, widget: &impl IsA<gtk::Widget>) -> gtk::Box {
    let row = gtk::Box::new(gtk::Orientation::Horizontal, 12);
    let labels = gtk::Box::new(gtk::Orientation::Vertical, 3);
    labels.set_hexpand(true);
    labels.append(
        &gtk::Label::builder()
            .label(title)
            .xalign(0.)
            .wrap(true)
            .build(),
    );
    if let Some(description) = description {
        let note = gtk::Label::builder()
            .label(description)
            .xalign(0.)
            .wrap(true)
            .build();
        note.add_css_class("dim-label");
        labels.append(&note);
    }
    widget.set_valign(gtk::Align::Center);
    widget
        .upcast_ref::<gtk::Widget>()
        .update_property(&[gtk::accessible::Property::Label(title)]);
    row.append(&labels);
    row.append(widget);
    row
}

fn slider(min: f64, max: f64, unit: &'static str) -> gtk::Scale {
    let scale = gtk::Scale::with_range(gtk::Orientation::Horizontal, min, max, 1.);
    scale.set_digits(0);
    scale.set_draw_value(true);
    scale.set_value_pos(gtk::PositionType::Right);
    scale.set_format_value_func(move |_, value| format!("{value:.0} {unit}"));
    scale
}

fn slider_row(title: &str, scale: &gtk::Scale) -> gtk::Box {
    let row = gtk::Box::new(gtk::Orientation::Vertical, 4);
    row.append(&gtk::Label::builder().label(title).xalign(0.).build());
    scale.update_property(&[gtk::accessible::Property::Label(title)]);
    row.append(scale);
    row
}

fn selected_fit(selection: &gtk::DropDown) -> Fit {
    match selection.selected() {
        1 => Fit::Contain,
        2 => Fit::Fill,
        _ => Fit::Cover,
    }
}

fn show_source(label: &gtk::Label, path: Option<&PathBuf>) {
    if let Some(path) = path {
        let name = path
            .file_name()
            .unwrap_or(path.as_os_str())
            .to_string_lossy();
        label.set_text(&name);
    } else {
        label.set_text("Однотонный фон");
    }
}

fn parse_color(text: &str) -> Option<[u8; 3]> {
    let code = text.strip_prefix('#')?;
    if code.len() != 6 || !code.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return None;
    }
    let value = u32::from_str_radix(code, 16).ok()?;
    Some([(value >> 16) as u8, (value >> 8) as u8, value as u8])
}
