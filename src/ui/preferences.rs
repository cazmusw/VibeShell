use super::*;

impl View {
    pub(super) fn settings(self: &Rc<Self>, source: Option<&gdk::Monitor>) {
        self.open_center(source, "home");
    }

    pub(super) fn open_settings_page(self: &Rc<Self>, section: &str) {
        self.open_center(None, section);
    }

    fn open_center(self: &Rc<Self>, source: Option<&gdk::Monitor>, page: &str) {
        if page == "audio-editor" {
            if let Some(monitor) = self.dialog_monitor(source, "") {
                self.show_audio(&monitor);
            }
            return;
        }
        let legacy = match page {
            "wallpaper-editor" => Some("wallpapers"),
            "panel-editor" => Some("panel"),
            _ => None,
        };
        if let Some(target) = legacy {
            self.legacy_preferences(source, PreferencesSection::General);
            if let Some(prefs) = self.preferences.borrow().as_ref() {
                prefs.pages.set_visible_child_name(target);
                prefs.window.present();
            }
            return;
        }
        let page = if page.is_empty() { "home" } else { page };
        let ok = std::env::current_exe().ok().and_then(|exe| {
            let bin = exe.parent()?.join("mosaic-settings");
            // Only execute the sibling from this installation, not an arbitrary PATH entry.
            std::process::Command::new(bin)
                .args(["--page", page])
                .spawn()
                .ok()
        });
        if let Some(mut child) = ok {
            self.close_dialog();
            std::thread::spawn(move || {
                let _ = child.wait();
            });
        } else {
            // Developer builds may only contain mosaic-shell. Keep controls available.
            self.legacy_preferences(
                source,
                match page {
                    "dock" => PreferencesSection::Dock,
                    "theme" => PreferencesSection::Appearance,
                    _ => PreferencesSection::General,
                },
            );
        }
    }

    pub(super) fn settings_section(
        self: &Rc<Self>,
        source: Option<&gdk::Monitor>,
        section: PreferencesSection,
    ) {
        self.open_center(
            source,
            match section {
                PreferencesSection::General => "home",
                PreferencesSection::Appearance => "theme",
                PreferencesSection::Dock => "dock",
            },
        );
    }

    fn legacy_preferences(
        self: &Rc<Self>,
        source: Option<&gdk::Monitor>,
        section: PreferencesSection,
    ) {
        let Some(monitor) = self.dialog_monitor(source, "") else {
            return;
        };
        let Some((window, body)) =
            self.dialog_window(DialogKind::Settings, &monitor, "Настройки Mosaic", 580, 550)
        else {
            if let Some(preferences) = self.preferences.borrow().as_ref() {
                preferences.pages.set_visible_child_name(section.name());
            }
            return;
        };
        let content = gtk::Box::new(gtk::Orientation::Vertical, 16);
        content.set_margin_top(20);
        content.set_margin_bottom(20);
        content.set_margin_start(24);
        content.set_margin_end(24);
        let managed = self.path.is_symlink();
        if managed {
            let note = label("Настройки управляются декларативной конфигурацией.");
            note.set_wrap(true);
            content.append(&note);
        }
        let pages = gtk::Stack::new();
        pages.set_hhomogeneous(false);
        pages.set_vhomogeneous(false);
        pages.set_vexpand(true);
        let tabs = gtk::StackSwitcher::builder().stack(&pages).build();
        tabs.add_css_class("settings-tabs");
        tabs.set_halign(gtk::Align::Start);
        content.append(&tabs);
        content.append(&pages);
        body.append(&content);

        let appearance = self.appearance();
        let general = gtk::Box::new(gtk::Orientation::Vertical, 14);
        let reduced = Self::settings_row("Уменьшить движение", &appearance.reduced);
        reduced.set_sensitive(!managed);
        general.append(&reduced);

        let close = gtk::Button::with_label("Завершить оболочку");
        close.set_halign(gtk::Align::Start);
        let app = self.app.downgrade();
        close.connect_clicked(move |_| {
            if let Some(app) = app.upgrade() {
                app.quit();
            }
        });
        general.append(&close);
        pages.add_titled(
            &general,
            Some(PreferencesSection::General.name()),
            "Основные",
        );

        let theme = gtk::Box::new(gtk::Orientation::Vertical, 14);
        theme.append(&Self::settings_row("Тема", &appearance.theme));
        theme.append(&Self::settings_row(
            "Толщина символических значков",
            &appearance.symbolic_weight,
        ));
        theme.set_sensitive(!managed);
        pages.add_titled(
            &theme,
            Some(PreferencesSection::Appearance.name()),
            "Оформление",
        );
        pages.add_titled(&self.wallpapers.page(&monitor), Some("wallpapers"), "Обои");

        let controls = gtk::Box::new(gtk::Orientation::Vertical, 14);
        controls.set_sensitive(!managed);
        let color_dialog = gtk::ColorDialog::builder()
            .title("Цвет фона Dock")
            .with_alpha(false)
            .build();
        let dock_color = gtk::ColorDialogButton::new(Some(color_dialog));
        dock_color.update_property(&[gtk::accessible::Property::Label("Цвет фона Dock")]);
        let reset_dock_color = gtk::Button::with_label("Цвет темы");
        let color_controls = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        color_controls.append(&dock_color);
        color_controls.append(&reset_dock_color);
        controls.append(&Self::settings_row("Цвет фона", &color_controls));
        let weak = Rc::downgrade(self);
        dock_color.connect_rgba_notify(move |picker| {
            if let Some(view) = weak.upgrade() {
                let color = picker.rgba();
                let [r, g, b] = [color.red(), color.green(), color.blue()]
                    .map(|component| (component * 255.).round() as u8);
                view.change(&format!("dock.background_color='#{r:02x}{g:02x}{b:02x}'"));
            }
        });
        let weak = Rc::downgrade(self);
        reset_dock_color.connect_clicked(move |_| {
            if let Some(view) = weak.upgrade() {
                view.change("dock.background_color=''");
            }
        });
        let dock_transparency = gtk::SpinButton::with_range(0., 100., 1.);
        controls.append(&Self::settings_row(
            "Прозрачность фона, %",
            &dock_transparency,
        ));
        let dock_edge = gtk::DropDown::from_strings(&["Снизу", "Слева", "Справа"]);
        controls.append(&Self::settings_row("Положение Dock", &dock_edge));
        let preferred = gtk::Entry::new();
        preferred.set_placeholder_text(Some("Авто (пусто)"));
        preferred.set_max_length(256);
        controls.append(&Self::settings_row("Экран Dock (connector)", &preferred));
        let output_names = self
            .output_info()
            .iter()
            .map(|o| o.connector.as_str())
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .collect::<Vec<_>>()
            .join(", ");
        let note = label(&format!(
            "Доступные выходы: {output_names}. Enter — применить."
        ));
        note.set_wrap(true);
        controls.append(&note);
        let weak = Rc::downgrade(self);
        preferred.connect_activate(move |entry| {
            if let Some(v) = weak.upgrade() {
                let value = toml::Value::String(entry.text().to_string());
                v.change(&format!("dock.preferred_output={value}"));
            }
        });
        let auto_hide = gtk::Switch::new();
        let current_output_only = gtk::Switch::new();
        controls.append(&Self::settings_row(
            "Окна только на экране Dock",
            &current_output_only,
        ));
        let all_outputs = gtk::Switch::new();
        controls.append(&Self::settings_row("Dock на каждом мониторе", &all_outputs));
        let show_utilities = gtk::Switch::new();
        controls.append(&Self::settings_row(
            "Показывать Корзину и каталог приложений",
            &show_utilities,
        ));
        controls.append(&Self::settings_row(
            "Автоматически скрывать Dock",
            &auto_hide,
        ));
        let magnification = gtk::Switch::new();
        controls.append(&Self::settings_row(
            "Увеличивать значки при наведении",
            &magnification,
        ));
        let minimize = gtk::Switch::new();
        controls.append(&Self::settings_row(
            "Повторный клик сворачивает активное окно",
            &minimize,
        ));
        let size = gtk::SpinButton::with_range(32., 80., 4.);
        controls.append(&Self::settings_row("Размер ячейки значка, px", &size));
        let visual_size = gtk::SpinButton::with_range(50., 100., 1.);
        controls.append(&Self::settings_row(
            "Размер изображения значка, %",
            &visual_size,
        ));
        let icon_filter = gtk::DropDown::from_strings(&ICON_FILTERS.map(|(_, _, label)| label));
        controls.append(&Self::settings_row(
            "Фильтрация растровых иконок",
            &icon_filter,
        ));
        let weak = Rc::downgrade(self);
        icon_filter.connect_selected_notify(move |widget| {
            if let Some(view) = weak.upgrade()
                && let Some((_, key, _)) = ICON_FILTERS.get(widget.selected() as usize)
            {
                view.change(&format!("dock.icon_filter='{key}'"));
            }
        });
        let show_delay = gtk::SpinButton::with_range(0., 2000., 50.);
        controls.append(&Self::settings_row("Задержка показа, мс", &show_delay));
        let hide_delay = gtk::SpinButton::with_range(100., 5000., 100.);
        controls.append(&Self::settings_row("Задержка скрытия, мс", &hide_delay));
        let hover_title = label("Анимация наведения");
        hover_title.set_xalign(0.);
        hover_title.set_margin_top(12);
        hover_title.add_css_class("heading");
        controls.append(&hover_title);
        let hover_values = HOVER_VALUES.map(|(label, _, min, max, step)| {
            let spin = gtk::SpinButton::with_range(min, max, step);
            controls.append(&Self::settings_row(label, &spin));
            spin
        });
        let hover_easing = gtk::DropDown::from_strings(&HOVER_EASINGS.map(|(_, _, text)| text));
        controls.append(&Self::settings_row("Кривая анимации", &hover_easing));
        let hover_cards = gtk::Switch::new();
        controls.append(&Self::settings_row(
            "Карточки окон при наведении",
            &hover_cards,
        ));
        let weak = Rc::downgrade(self);
        hover_easing.connect_selected_notify(move |widget| {
            if let Some(v) = weak.upgrade()
                && let Some((_, name, _)) = HOVER_EASINGS.get(widget.selected() as usize)
            {
                v.change(&format!("dock.hover.easing='{name}'"));
            }
        });
        let weak = Rc::downgrade(self);
        let panel = LayoutEditor::new(move |edit| {
            if let Some(view) = weak.upgrade() {
                view.edit_panel(edit);
            }
        });
        let info = label(
            "Порядок закреплений меняется перетаскиванием в Dock.\nПравый клик по значку открывает действия приложения.",
        );
        info.set_wrap(true);
        info.set_xalign(0.);
        controls.append(&info);
        let panel_controls = gtk::Box::new(gtk::Orientation::Vertical, 14);
        panel_controls.set_sensitive(!managed);
        let panel_transparency = gtk::SpinButton::with_range(0., 100., 1.);
        panel_controls.append(&Self::settings_row(
            "Прозрачность фона, %",
            &panel_transparency,
        ));
        panel_controls.append(panel.widget());
        for (key, title, page) in [
            (PreferencesSection::Dock.name(), "Dock", &controls),
            ("panel", "Панель", &panel_controls),
        ] {
            let scroll = gtk::ScrolledWindow::builder()
                .hscrollbar_policy(gtk::PolicyType::Never)
                .child(page)
                .build();
            pages.add_titled(&scroll, Some(key), title);
        }
        pages.set_visible_child_name(section.name());
        let error = label("");
        error.set_visible(false);
        error.set_wrap(true);
        error.set_margin_top(8);
        error.set_margin_bottom(8);
        error.set_margin_start(24);
        error.set_margin_end(24);
        body.append(&error);
        let weak = Rc::downgrade(self);
        dock_edge.connect_selected_notify(move |dropdown| {
            if let Some(view) = weak.upgrade() {
                let edge = match dropdown.selected() {
                    0 => "bottom",
                    1 => "left",
                    2 => "right",
                    _ => return,
                };
                view.change(&format!("dock.edge='{edge}'"));
            }
        });
        for (widget, key) in [
            (&auto_hide, "dock.auto_hide"),
            (&current_output_only, "dock.current_output_only"),
            (&all_outputs, "dock.all_outputs"),
            (&show_utilities, "dock.show_utilities"),
            (&magnification, "dock.magnification"),
            (&hover_cards, "dock.hover.cards_enabled"),
            (&minimize, "dock.minimize_on_click"),
        ] {
            let weak = Rc::downgrade(self);
            widget.connect_active_notify(move |w| {
                if let Some(v) = weak.upgrade() {
                    v.change(&format!("{key}={}", w.is_active()));
                }
            });
        }
        for (widget, key) in [
            (&size, "dock.icon_size"),
            (&visual_size, "dock.icon_visual_percent"),
            (&show_delay, "dock.show_delay_ms"),
            (&hide_delay, "dock.hide_delay_ms"),
            (&panel_transparency, "panel.transparency_percent"),
            (&dock_transparency, "dock.transparency_percent"),
        ] {
            let weak = Rc::downgrade(self);
            widget.connect_value_changed(move |w| {
                if let Some(v) = weak.upgrade() {
                    v.change(&format!("{key}={}", w.value_as_int()));
                }
            });
        }
        for (widget, (_, key, ..)) in hover_values.iter().zip(HOVER_VALUES) {
            let weak = Rc::downgrade(self);
            widget.connect_value_changed(move |w| {
                if let Some(v) = weak.upgrade() {
                    v.change(&format!("{key}={}", w.value_as_int()));
                }
            });
        }
        *self.preferences.borrow_mut() = Some(Preferences {
            window: window.clone(),
            pages,
            appearance,
            dock_edge,
            preferred,
            current_output_only,
            all_outputs,
            show_utilities,
            auto_hide,
            magnification,
            hover_values,
            hover_easing,
            hover_cards,
            minimize,
            size,
            visual_size,
            icon_filter,
            show_delay,
            hide_delay,
            panel_transparency,
            dock_transparency,
            dock_color,
            reset_dock_color,
            panel,
            error,
        });
        self.sync_preferences();
        window.present();
    }
}
