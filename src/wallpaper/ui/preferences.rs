pub(super) use super::editor_widgets::row;
use super::editor_widgets::{slider, slider_row};
use super::*;
use crate::wallpaper::tr;

impl Editor {
    pub(super) fn page(self: &Rc<Self>, initial: Option<&gdk::Monitor>) -> gtk::Box {
        let root = gtk::Box::new(gtk::Orientation::Vertical, 12);
        let columns = gtk::Box::new(gtk::Orientation::Vertical, 12);
        let body = gtk::Box::new(gtk::Orientation::Vertical, 12);
        let names = gtk::StringList::new(&[]);
        for name in self.monitors().iter().filter_map(gdk::Monitor::connector) {
            names.append(&name);
        }
        let monitor = gtk::DropDown::new(Some(names.clone()), gtk::Expression::NONE);
        if let Some(name) = initial.and_then(gdk::Monitor::connector)
            && let Some(index) =
                (0..names.n_items()).find(|&index| names.string(index).as_ref() == Some(&name))
        {
            monitor.set_selected(index);
        }
        let display_model = self.display.monitors();
        let changed = display_model.connect_items_changed({
            let monitor = monitor.downgrade();
            let names = names.downgrade();
            move |model, _, _, _| {
                let (Some(monitor), Some(names)) = (monitor.upgrade(), names.upgrade()) else {
                    return;
                };
                let old = names.string(monitor.selected());
                let connectors: Vec<_> = (0..model.n_items())
                    .filter_map(|i| model.item(i)?.downcast::<gdk::Monitor>().ok()?.connector())
                    .collect();
                let strings: Vec<_> = connectors.iter().map(|n| n.as_str()).collect();
                names.splice(0, names.n_items(), &strings);
                if let Some(pos) = connectors.iter().position(|v| Some(v) == old.as_ref()) {
                    monitor.set_selected(pos as u32);
                }
            }
        });
        let handler = RefCell::new(Some(changed));
        root.connect_destroy(move |_| {
            if let Some(id) = handler.borrow_mut().take() {
                display_model.disconnect(id);
            }
        });
        let all = gtk::CheckButton::with_label(tr(
            "Применить ко всем подключённым мониторам",
            "Apply to every connected display",
        ));
        let fit = gtk::DropDown::from_strings(&[
            tr("Заполнить", "Cover"),
            tr("Вписать", "Contain"),
            tr("Растянуть", "Stretch"),
        ]);
        let fps = slider(1., 240., tr("кадр/с", "FPS"));
        let dim = slider(0., 100., "%");
        let follow = gtk::Switch::new();
        let quality = gtk::DropDown::from_strings(&[
            tr("Экономичный · 540p", "Economy · 540p"),
            tr("Высокий · 1080p", "High · 1080p"),
            tr("Максимальный · исходное", "Maximum · native"),
        ]);
        let hardware = gtk::Switch::new();
        let tone = gtk::Switch::new();
        let hdr = gtk::Switch::new();
        let audio = gtk::CheckButton::with_label(tr(
            "Разрешить спектр системного звука для этого Web-проекта (без микрофона)",
            "Allow desktop audio spectrum for this Web project (no microphone)",
        ));
        let independent = gtk::Switch::new();
        let span = gtk::CheckButton::with_label(tr(
            "Панорама всех мониторов (общий холст и свойства)",
            "Span all displays (shared canvas and properties)",
        ));
        // Long privacy and panorama labels must reflow inside the Settings sidebar layout.
        // Keep the native toggle and its accessible name; only change label wrapping.
        for toggle in [&all, &audio, &span] {
            if let Some(label) = toggle.last_child().and_downcast::<gtk::Label>() {
                label.set_wrap(true);
                label.set_wrap_mode(gtk::pango::WrapMode::WordChar);
                label.set_xalign(0.);
            }
        }
        let battery = gtk::Switch::new();
        let saver = gtk::Switch::new();
        let metrics = gtk::Switch::new();
        let pause = gtk::Switch::new();
        let preview = Preview::new();
        let color = gtk::Entry::builder().width_chars(8).max_length(7).build();
        color.set_placeholder_text(Some("#1e1e2e"));
        let choose = gtk::Button::with_label(tr("Выбрать файл…", "Choose file…"));
        let loop_video = gtk::Switch::new();
        let clear = gtk::Button::with_label(tr("Только цвет", "Solid color"));
        let selected = gtk::Label::new(None);
        selected.add_css_class("wallpaper-source");
        selected.set_ellipsize(gtk::pango::EllipsizeMode::Middle);
        selected.set_xalign(0.);
        let apply = gtk::Button::with_label(tr("Применить", "Apply"));
        apply.add_css_class("suggested-action");
        let reset =
            gtk::Button::with_label(tr("Вернуть системный фон", "Restore system background"));
        let status = gtk::Label::new(None);
        status.set_xalign(0.);
        status.set_wrap(true);
        let source_file = Rc::new(RefCell::new(None::<PathBuf>));
        let dirty = Rc::new(Cell::new(false));

        root.append(&row(tr("Монитор", "Display"), None, &monitor));
        root.append(&all);
        let card = gtk::Box::new(gtk::Orientation::Vertical, 9);
        card.add_css_class("mosaic-card");
        card.add_css_class("settings-card");
        card.set_valign(gtk::Align::Start);
        card.set_halign(gtk::Align::Fill);
        preview.widget.set_halign(gtk::Align::Start);
        preview.widget.set_size_request(224, 126);
        card.append(&preview.widget);
        card.append(&preview.play);
        let expand = gtk::Button::with_label(tr("Открыть предпросмотр…", "Open preview…"));
        expand.connect_clicked({
            let root = Rc::downgrade(self);
            let source = source_file.clone();
            let monitor = monitor.downgrade();
            let names = names.downgrade();
            let status = status.downgrade();
            move |_| {
                let Some(path) = source.borrow().clone() else {
                    if let Some(status) = status.upgrade() {
                        status.set_text(tr("Сначала выберите файл.", "Choose a file first."));
                    }
                    return;
                };
                if let (Some(state), Some(sel), Some(names)) =
                    (root.upgrade(), monitor.upgrade(), names.upgrade())
                    && let Some(n) = names.string(sel.selected())
                    && let Some(m) = state
                        .monitors()
                        .iter()
                        .find(|m| m.connector().as_ref() == Some(&n))
                        .cloned()
                {
                    state.preview_external(&m, path);
                }
            }
        });
        card.append(&expand);
        card.append(&selected);
        let source = gtk::Box::new(gtk::Orientation::Vertical, 6);
        source.append(&choose);
        let spectrum_ui = audio.clone();
        let engine = crate::wallpaper::engine_ui::button(&monitor, &status, {
            let source_file = source_file.clone();
            let selected = selected.clone();
            let status = status.clone();
            let preview = preview.clone();
            move |project| {
                spectrum_ui.set_active(false);
                spectrum_ui.set_sensitive(matches!(
                    project.kind,
                    crate::wallpaper::engine::ProjectKind::Web
                ));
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
        columns.append(&body);
        root.append(&columns);

        let appearance = section(tr("Оформление", "Appearance"));
        appearance.append(&slider_row(tr("Затемнение", "Dimming"), &dim));
        appearance.append(&row(tr("Подгонка", "Fit"), None, &fit));
        appearance.append(&row(tr("Цвет фона", "Background color"), None, &color));
        body.append(&appearance);

        let playback = section(tr("Анимация", "Playback"));
        playback.append(&slider_row(tr("Частота кадров", "Frame rate cap"), &fps));
        playback.append(&row(
            tr("По частоте монитора", "Match display refresh"),
            Some(tr(
                "Если частота монитора неизвестна, используется заданный предел FPS.",
                "If the refresh rate is unknown, the manual FPS cap is used.",
            )),
            &follow,
        ));
        playback.append(&row(
            tr("Профиль декодирования","Decode profile"),
            Some(tr("В максимальном режиме кадры не уменьшаются. Для 8K требуется больше памяти и пропускной способности.",
                "Maximum keeps native frame dimensions and uses more memory and bandwidth at 8K.")),
            &quality,
        ));
        playback.append(&row(
            tr("Зацикливать видео", "Loop video"),
            None,
            &loop_video,
        ));
        playback.append(&row(
            tr("Пауза на всех мониторах", "Pause on all displays"),
            Some(tr(
                "При полноэкранном окне или игре",
                "When an app or game is fullscreen",
            )),
            &pause,
        ));
        playback.append(&row(
            tr(
                "Независимое видео монитора",
                "Independent video per display",
            ),
            Some(tr(
                "Иначе одинаковые зацикленные видео используют общий декодер.",
                "Otherwise identical looping videos share a decoder.",
            )),
            &independent,
        ));
        playback.append(&row(
            tr("Пауза при работе от батареи", "Pause on battery"),
            None,
            &battery,
        ));
        playback.append(&row(
            tr("Пауза в режиме энергосбережения", "Pause in power saver"),
            None,
            &saver,
        ));
        playback.append(&row(
            tr("Статистика кадров на фоне", "Desktop frame statistics"),
            Some(tr(
                "Разрешение декодированного кадра и фактические интервалы подачи кадров в GTK.",
                "Decoded frame size and measured texture delivery to GTK, not display scanout.",
            )),
            &metrics,
        ));
        playback.append(&row(
            tr("Аппаратный декодер видео", "Hardware video decoding"),
            Some(tr(
                "FFmpeg выбирает доступный декодер; возможен переход на программный.",
                "FFmpeg selects a decoder; software fallback is possible.",
            )),
            &hardware,
        ));
        playback.append(&row(
            tr(
                "Преобразовывать HDR-видео в SDR",
                "Tone-map HDR video to SDR",
            ),
            Some(tr(
                "Явно преобразовать HLG и PQ в SDR. Передача PQ без преобразования имеет приоритет, если включена.",
                "Explicitly convert HLG and PQ to SDR. Tagged PQ takes priority when enabled.",
            )),
            &tone,
        ));
        playback.append(&row(tr("Цветоуправляемый HDR10 (PQ)","Color-managed HDR10 (PQ)"),
            Some(tr("Передаёт GTK цвет BT.2020 PQ без тонального сжатия. Физический HDR требует поддержки дисплея и композитора; иначе GTK преобразует цвета.",
            "Delivers full-range tagged BT.2020 PQ to GTK. The compositor/display determines HDR scanout; GTK may convert on SDR displays.")),&hdr));
        playback.append(&span);
        playback.append(&audio);
        body.append(&playback);
        let playlist = super::playlist_editor::Editor::new(source_file.clone(), &status);
        let queue = section(tr("Плейлист монитора", "Display playlist"));
        queue.append(&playlist.widget);
        body.append(&queue);
        let update = Rc::new({
            let preview = preview.clone();
            let quality = quality.downgrade();
            let fps = fps.downgrade();
            let loop_video = loop_video.downgrade();
            let hardware = hardware.downgrade();
            let tone = tone.downgrade();
            let hdr = hdr.downgrade();
            let follow = follow.downgrade();
            let monitor = monitor.downgrade();
            let names = names.downgrade();
            let manager = Rc::downgrade(self);
            move || {
                if let (Some(q), Some(f), Some(l)) =
                    (quality.upgrade(), fps.upgrade(), loop_video.upgrade())
                {
                    let refresh = monitor
                        .upgrade()
                        .and_then(|m| names.upgrade()?.string(m.selected()))
                        .and_then(|name| {
                            manager
                                .upgrade()?
                                .monitors()
                                .iter()
                                .find(|m| m.connector().as_ref() == Some(&name))
                                .map(|m| m.refresh_rate())
                        })
                        .unwrap_or(0);
                    let cap = crate::wallpaper::render_policy::Rate::display_cap(
                        f.value().round() as u32,
                        follow.upgrade().is_some_and(|s| s.is_active()),
                        refresh,
                    );
                    preview.set_options(
                        cap,
                        l.is_active(),
                        q.selected() == 1,
                        q.selected() == 2,
                        crate::wallpaper::DecoderOptions {
                            allow_hardware: hardware.upgrade().is_some_and(|s| s.is_active()),
                            color_managed_pq: hdr.upgrade().is_some_and(|s| s.is_active()),
                            tone_map_hdr: tone.upgrade().is_some_and(|s| s.is_active()),
                        },
                    );
                }
            }
        });
        follow.connect_active_notify({
            let update = update.clone();
            let fps = fps.downgrade();
            move |f| {
                if let Some(widget) = fps.upgrade() {
                    widget.set_sensitive(!f.is_active());
                }
                update();
            }
        });
        monitor.connect_selected_notify({
            let update = update.clone();
            move |_| update()
        });
        quality.connect_selected_notify({
            let update = update.clone();
            move |_| update()
        });
        fps.connect_value_changed({
            let update = update.clone();
            move |_| update()
        });
        hardware.connect_active_notify({
            let update = update.clone();
            move |_| update()
        });
        hdr.connect_active_notify({
            let update = update.clone();
            move |_| update()
        });
        tone.connect_active_notify({
            let update = update.clone();
            move |_| update()
        });
        loop_video.connect_active_notify(move |_| update());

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
            let playlist = playlist.clone();
            let follow = follow.clone();
            let (hardware, tone) = (hardware.clone(), tone.clone());
            let hdr = hdr.clone();
            let audio = audio.clone();
            let span = span.clone();
            let (independent, battery, saver, metrics) = (
                independent.clone(),
                battery.clone(),
                saver.clone(),
                metrics.clone(),
            );
            let pause = pause.clone();
            let loop_video = loop_video.clone();
            let color = color.clone();
            let source_file = source_file.clone();
            let selected = selected.clone();
            let reset = reset.downgrade();
            let apply = apply.downgrade();
            let status = status.clone();
            let preview = preview.clone();
            move |index| {
                let Some(wallpapers) = wallpapers.upgrade() else {
                    return;
                };
                let writable = names.string(index).is_some() && !wallpapers.path.is_symlink();
                if let Some(apply) = apply.upgrade() {
                    apply.set_sensitive(writable);
                }
                if let Some(reset) = reset.upgrade() {
                    reset.set_sensitive(false);
                }
                let settings = match Settings::load(&wallpapers.path) {
                    Ok(cfg) => cfg,
                    Err(error) => {
                        if let Some(apply) = apply.upgrade() {
                            apply.set_sensitive(false)
                        }
                        status.set_text(&error.to_string());
                        return;
                    }
                };
                let preference = names
                    .string(index)
                    .and_then(|name| settings.outputs.get(name.as_str()));
                if let Some(reset) = reset.upgrade() {
                    reset.set_sensitive(preference.is_some() && !wallpapers.path.is_symlink());
                }
                let value = preference.cloned().unwrap_or_default();
                preview.set_connector(names.string(index).map(|s| s.to_string()));
                let [r, g, b] = value.color;
                color.set_text(&format!("#{r:02x}{g:02x}{b:02x}"));
                fit.set_selected(match value.fit {
                    Fit::Cover => 0,
                    Fit::Contain => 1,
                    Fit::Fill => 2,
                });
                fps.set_value(f64::from(value.fps));
                follow.set_active(value.match_monitor_rate);
                dim.set_value(f64::from(value.dim.min(100)));
                quality.set_selected(if value.native_quality {
                    2
                } else {
                    u32::from(value.high_quality)
                });
                playlist.set(&value.playlist);
                hardware.set_active(value.decoder.allow_hardware);
                tone.set_active(value.decoder.tone_map_hdr);
                hdr.set_active(value.decoder.color_managed_pq);
                independent.set_active(value.independent_video);
                span.set_active(value.span_displays);
                battery.set_active(value.pause_on_battery);
                saver.set_active(value.pause_on_power_saver);
                metrics.set_active(value.show_metrics);
                audio.set_active(
                    value.spectrum_project.is_some()
                        && value.spectrum_project.as_ref() == selected_path(&value),
                );
                audio.set_sensitive(
                    selected_path(&value).is_some_and(|p| crate::wallpaper::live::manifest(p)),
                );
                pause.set_active(value.pause_for_fullscreen_elsewhere);
                loop_video.set_active(value.loop_video);
                show_source(&selected, selected_path(&value));
                preview.set_source(selected_path(&value).map(PathBuf::as_path));
                source_file.replace(value.video.or(value.image));
                status.set_text(if names.n_items() == 0 {
                    tr("Нет подключённых дисплеев.", "No connected displays.")
                } else if wallpapers.path.is_symlink() {
                    tr(
                        "Настройки управляются внешней конфигурацией.",
                        "Wallpaper settings are managed externally.",
                    )
                } else {
                    ""
                });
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
                        tr("Выберите обои", "Choose wallpaper"),
                        tr("Изображения и видео", "Images and videos"),
                        &[
                            "avif", "gif", "jpg", "jpeg", "png", "apng", "webp", "mp4", "m4v",
                            "mov", "mkv", "webm",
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
            let context = Rc::downgrade(self);
            let names = names.clone();
            let all = all.clone();
            let monitor = monitor.clone();
            let dirty = dirty.clone();
            let color = color.clone();
            let fit = fit.clone();
            let fps = fps.clone();
            let dim = dim.clone();
            let quality = quality.clone();
            let playlist = playlist.clone();
            let follow = follow.clone();
            let (hardware, tone) = (hardware.clone(), tone.clone());
            let hdr = hdr.clone();
            let audio = audio.clone();
            let span = span.clone();
            let (independent, battery, saver, metrics) = (
                independent.clone(),
                battery.clone(),
                saver.clone(),
                metrics.clone(),
            );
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
                        status.set_text(tr(
                            "Введите цвет в формате #RRGGBB.",
                            "Enter a color as #RRGGBB.",
                        ));
                        return;
                    };
                    let file = source_file.borrow().clone();
                    let video = file.as_deref().is_some_and(is_video);
                    let (image, video) = if video { (None, file) } else { (file, None) };
                    Some(Preference {
                        spectrum_project: image
                            .as_ref()
                            .filter(|p| audio.is_active() && crate::wallpaper::live::manifest(p))
                            .cloned(),
                        live_viewport: None,
                        live_connector: None,
                        color: rgb,
                        image,
                        video,
                        loop_video: loop_video.is_active(),
                        fit: selected_fit(&fit),
                        fps: fps.value().round() as u32,
                        match_monitor_rate: follow.is_active(),
                        dim: dim.value().round() as u8,
                        high_quality: quality.selected() == 1,
                        native_quality: quality.selected() == 2,
                        playlist: playlist.get(),
                        decoder: crate::wallpaper::DecoderOptions {
                            allow_hardware: hardware.is_active(),
                            tone_map_hdr: tone.is_active(),
                            color_managed_pq: hdr.is_active(),
                        },
                        span_displays: span.is_active(),
                        independent_video: independent.is_active() && !span.is_active(),
                        pause_on_battery: battery.is_active(),
                        pause_on_power_saver: saver.is_active(),
                        show_metrics: metrics.is_active(),
                        pause_for_fullscreen_elsewhere: pause.is_active(),
                    })
                };
                status.set_text(tr("Применение обоев…", "Applying wallpaper…"));
                let (monitor, status, dirty, refresh) = (
                    monitor.clone(),
                    status.clone(),
                    dirty.clone(),
                    refresh.clone(),
                );
                let targets: Vec<String> = if !remove && all.is_active() {
                    (0..names.n_items())
                        .filter_map(|i| names.string(i))
                        .map(|n| n.to_string())
                        .collect()
                } else {
                    vec![name.to_string()]
                };
                monitor.set_sensitive(false);
                let columns = columns.clone();
                if let Some(columns) = columns.upgrade() {
                    columns.set_sensitive(false);
                }
                glib::spawn_future_local(async move {
                    let result = context.save_targets(targets, value).await;
                    dirty.set(false);
                    monitor.set_sensitive(true);
                    if let Some(columns) = columns.upgrade() {
                        columns.set_sensitive(true);
                    }
                    match result {
                        Ok(()) => {
                            refresh(monitor.selected());
                            status.set_text(tr("Обои сохранены", "Wallpaper saved"));
                        }
                        Err(error) => {
                            diagnostics::event("settings", "wallpaper_apply_failed", 1);
                            status.set_text(&format!(
                                "{}: {error}",
                                tr("Не удалось применить обои", "Could not apply wallpaper")
                            ));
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
    content.add_css_class("mosaic-card");
    content.add_css_class("settings-card");
    let heading = gtk::Label::builder().label(title).xalign(0.).build();
    heading.add_css_class("heading");
    content.append(&heading);
    content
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
        label.set_text(tr("Однотонный фон", "Solid color"));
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
