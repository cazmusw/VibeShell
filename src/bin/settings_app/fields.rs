use super::catalog::Text;
pub type Options = &'static [(&'static str, Text)];
#[derive(Clone, Copy)]
pub enum Kind {
    Toggle,
    Number(i64, i64, i64),
    Choice(Options),
    Color,
    String,
}
pub struct Field {
    pub page: &'static str,
    pub key: &'static str,
    pub name: Text,
    pub desc: Text,
    pub kind: Kind,
}
const THEMES: Options = &[
    ("system", Text("Системная", "System")),
    ("light", Text("Светлая", "Light")),
    ("dark", Text("Тёмная", "Dark")),
];
const WEIGHTS: Options = &[
    ("default", Text("Обычные", "Default")),
    ("medium", Text("Средние", "Medium")),
    ("bold", Text("Жирные", "Bold")),
];
const EDGES: Options = &[
    ("bottom", Text("Снизу", "Bottom")),
    ("left", Text("Слева", "Left")),
    ("right", Text("Справа", "Right")),
];
const FILTERS: Options = &[
    ("linear", Text("Обычный", "Linear")),
    ("smooth", Text("Сглаженный", "Smooth")),
    ("nearest", Text("Пиксельный", "Nearest")),
];
const EASING: Options = &[
    ("linear", Text("Линейная", "Linear")),
    ("ease_out", Text("Замедление", "Ease out")),
    ("ease_in_out", Text("Плавная", "Ease in/out")),
];
const PANEL_EDGES: Options = &[
    ("top", Text("Сверху", "Top")),
    ("bottom", Text("Снизу", "Bottom")),
];
const CLOCK: Options = &[
    (
        "weekday_time",
        Text("День недели и время", "Weekday and time"),
    ),
    ("time24", Text("24 часа", "24 hours")),
    ("time12", Text("12 часов", "12 hours")),
    ("date_time", Text("Дата и время", "Date and time")),
];
const DENSITIES: Options = &[
    ("compact", Text("Компактная", "Compact")),
    ("comfortable", Text("Обычная", "Comfortable")),
    ("spacious", Text("Свободная", "Spacious")),
];
const ACCENT_SOURCES: Options = &[
    ("system", Text("Системный", "System")),
    ("wallpaper", Text("Из обоев", "From wallpaper")),
];
const MATERIALS: Options = &[
    ("solid", Text("Сплошной фон", "Solid")),
    ("wallpaper_tint", Text("Оттенок обоев", "Wallpaper tint")),
];
const LANGUAGES: Options = &[
    ("system", Text("Системный", "System")),
    ("ru", Text("Русский", "Русский")),
    ("en", Text("English", "English")),
];
pub const FIELDS: &[Field] = &[
    Field {
        page: "rendering",
        key: "general.shell_gpu",
        name: Text("Видеокарта оболочки при запуске", "Shell GPU at startup"),
        desc: Text(
            "Запишите выбор и перезапустите оболочку. Если видеокарта недоступна, выбор останется за системой.",
            "Save and restart the shell. If the GPU is unavailable, the system chooses automatically.",
        ),
        kind: Kind::Choice(&[
            ("auto", Text("Автоматически", "Automatic")),
            ("amd", Text("AMD Radeon", "AMD Radeon")),
            ("nvidia", Text("NVIDIA", "NVIDIA")),
            ("intel", Text("Intel", "Intel")),
        ]),
    },
    Field {
        page: "language",
        key: "general.language",
        name: Text("Язык интерфейса Mosaic", "Mosaic display language"),
        desc: Text(
            "Меняет язык приложений Mosaic без изменения локали операционной системы.",
            "Changes the language of Mosaic applications without changing the operating-system locale.",
        ),
        kind: Kind::Choice(LANGUAGES),
    },
    Field {
        page: "theme",
        key: "theme.material",
        name: Text("Материал поверхностей", "Surface material"),
        desc: Text(
            "Сплошной фон или матовый оттенок обоев. Не размывает окна позади.",
            "Solid background or a matte tint derived from the wallpaper. Does not blur windows behind it.",
        ),
        kind: Kind::Choice(MATERIALS),
    },
    Field {
        page: "theme",
        key: "theme.surface_opacity",
        name: Text("Непрозрачность поверхностей", "Surface opacity"),
        desc: Text(
            "Непрозрачность собственной поверхности Mosaic в процентах. Для уменьшения прозрачности выберите 100.",
            "Opacity of Mosaic’s own surfaces. Use 100 percent to reduce transparency.",
        ),
        kind: Kind::Number(88, 100, 1),
    },
    Field {
        page: "theme",
        key: "theme.accent_source",
        name: Text(
            "Источник автоматического акцента",
            "Automatic accent source",
        ),
        desc: Text(
            "При выборе источника ручной цвет сбрасывается. Можно снова задать свой цвет ниже.",
            "Selecting a source clears the manual override. You can choose a custom color below.",
        ),
        kind: Kind::Choice(ACCENT_SOURCES),
    },
    Field {
        page: "dock",
        key: "dock.enabled",
        name: Text("Показывать Dock", "Show Dock"),
        desc: Text(
            "Показывать панель запуска приложений",
            "Display the application dock",
        ),
        kind: Kind::Toggle,
    },
    Field {
        page: "dock",
        key: "dock.spacing",
        name: Text("Расстояние между значками", "Icon spacing"),
        desc: Text(
            "Промежуток между приложениями в пикселях",
            "Gap between applications in pixels",
        ),
        kind: Kind::Number(0, 24, 1),
    },
    Field {
        page: "dock",
        key: "dock.padding",
        name: Text("Внутренние отступы Dock", "Dock padding"),
        desc: Text(
            "Свободное пространство вокруг значков в пикселях",
            "Space around icons in pixels",
        ),
        kind: Kind::Number(0, 24, 1),
    },
    Field {
        page: "dock",
        key: "dock.corner_radius",
        name: Text("Скругление Dock", "Dock corner radius"),
        desc: Text(
            "Радиус углов панели в пикселях",
            "Dock corner radius in pixels",
        ),
        kind: Kind::Number(0, 32, 1),
    },
    Field {
        page: "dock",
        key: "dock.show_running_indicators",
        name: Text("Индикаторы приложений", "Running app indicators"),
        desc: Text(
            "Отмечать приложения с открытыми окнами",
            "Mark applications that have open windows",
        ),
        kind: Kind::Toggle,
    },
    Field {
        page: "dock",
        key: "dock.show_pins",
        name: Text("Закреплённые приложения", "Show pinned apps"),
        desc: Text(
            "Отображать закреплённые приложения даже без открытых окон",
            "Show pinned applications even without an open window",
        ),
        kind: Kind::Toggle,
    },
    Field {
        page: "panel",
        key: "panel.edge",
        name: Text("Расположение панели", "Panel position"),
        desc: Text(
            "Край монитора для панели задач",
            "Screen edge for the taskbar",
        ),
        kind: Kind::Choice(PANEL_EDGES),
    },
    Field {
        page: "panel",
        key: "panel.height",
        name: Text("Высота панели", "Panel height"),
        desc: Text(
            "Высота строки панели в пикселях",
            "Panel row height in pixels",
        ),
        kind: Kind::Number(24, 72, 1),
    },
    Field {
        page: "panel",
        key: "panel.icon_size",
        name: Text("Размер значков панели", "Panel icon size"),
        desc: Text("Размер значков в пикселях", "Panel icon size in pixels"),
        kind: Kind::Number(12, 36, 1),
    },
    Field {
        page: "panel",
        key: "panel.background_color",
        name: Text("Фон панели", "Panel background"),
        desc: Text(
            "Выбрать цвет или использовать цвет темы",
            "Choose a background or use the theme color",
        ),
        kind: Kind::Color,
    },
    Field {
        page: "panel",
        key: "panel.clock_format",
        name: Text("Формат часов", "Clock format"),
        desc: Text(
            "Формат времени и даты верхней панели",
            "Taskbar time and date format",
        ),
        kind: Kind::Choice(CLOCK),
    },
    Field {
        page: "panel",
        key: "panel.all_outputs",
        name: Text("Панель на всех экранах", "Panel on every display"),
        desc: Text(
            "Показывать панель на дополнительных мониторах",
            "Show a taskbar on additional monitors",
        ),
        kind: Kind::Toggle,
    },
    Field {
        page: "theme",
        key: "theme.density",
        name: Text("Плотность интерфейса", "Interface density"),
        desc: Text(
            "Расстояние между элементами системных приложений",
            "Spacing between controls in Mosaic applications",
        ),
        kind: Kind::Choice(DENSITIES),
    },
    Field {
        page: "theme",
        key: "theme.radius",
        name: Text("Скругление элементов", "Surface corner radius"),
        desc: Text(
            "Радиус углов элементов Mosaic в пикселях",
            "Corner radius of Mosaic surfaces in pixels",
        ),
        kind: Kind::Number(0, 24, 1),
    },
    Field {
        page: "theme",
        key: "theme.animation_percent",
        name: Text("Длительность анимации", "Animation duration"),
        desc: Text(
            "Длительность переходов в процентах от стандартной",
            "Transition duration as a percentage of the default",
        ),
        kind: Kind::Number(50, 200, 5),
    },
    Field {
        page: "theme",
        key: "theme.mode",
        name: Text("Тема приложения", "App theme"),
        desc: Text(
            "Системная, светлая или тёмная палитра",
            "Follow system colors or choose a light or dark palette",
        ),
        kind: Kind::Choice(THEMES),
    },
    Field {
        page: "theme",
        key: "theme.accent",
        name: Text("Акцентный цвет", "Accent color"),
        desc: Text(
            "Цвет выделения интерфейса; пустое значение следует теме",
            "Interface highlight; reset to follow the system",
        ),
        kind: Kind::Color,
    },
    Field {
        page: "theme",
        key: "theme.symbolic_icon_weight",
        name: Text("Толщина значков", "Icon weight"),
        desc: Text(
            "Толщина контуров символических значков оболочки",
            "Weight of the shell’s symbolic icons",
        ),
        kind: Kind::Choice(WEIGHTS),
    },
    Field {
        page: "motion",
        key: "general.reduced_motion",
        name: Text("Уменьшить движение", "Reduce motion"),
        desc: Text(
            "Ограничить анимацию системных приложений Mosaic",
            "Limit animations in Mosaic system apps",
        ),
        kind: Kind::Toggle,
    },
    Field {
        page: "notifications",
        key: "general.do_not_disturb",
        name: Text("Не беспокоить", "Do not disturb"),
        desc: Text(
            "Не показывать всплывающие баннеры уведомлений",
            "Suppress transient notification banners",
        ),
        kind: Kind::Toggle,
    },
    Field {
        page: "dock",
        key: "dock.edge",
        name: Text("Положение Dock", "Dock position"),
        desc: Text(
            "Край экрана для панели приложений",
            "Screen edge for the app dock",
        ),
        kind: Kind::Choice(EDGES),
    },
    Field {
        page: "dock",
        key: "dock.icon_size",
        name: Text("Размер значков", "Icon size"),
        desc: Text(
            "Размер ячейки приложения в пикселях",
            "Size of each app cell in pixels",
        ),
        kind: Kind::Number(32, 80, 4),
    },
    Field {
        page: "dock",
        key: "dock.icon_visual_percent",
        name: Text("Заполнение значка", "Icon coverage"),
        desc: Text(
            "Размер изображения в процентах от ячейки",
            "Image size as a percentage of the cell",
        ),
        kind: Kind::Number(50, 100, 1),
    },
    Field {
        page: "dock",
        key: "dock.icon_filter",
        name: Text("Сглаживание значков", "Icon smoothing"),
        desc: Text(
            "Фильтр масштабирования растровых значков",
            "Scaling filter for bitmap icons",
        ),
        kind: Kind::Choice(FILTERS),
    },
    Field {
        page: "dock",
        key: "dock.background_color",
        name: Text("Цвет фона Dock", "Dock background"),
        desc: Text(
            "Выберите цвет или вернитесь к цвету темы",
            "Choose a color or restore the theme color",
        ),
        kind: Kind::Color,
    },
    Field {
        page: "dock",
        key: "dock.transparency_percent",
        name: Text("Прозрачность Dock", "Dock transparency"),
        desc: Text(
            "Доля прозрачности фона в процентах",
            "Background transparency, in percent",
        ),
        kind: Kind::Number(0, 100, 1),
    },
    Field {
        page: "dock",
        key: "dock.window_gap",
        name: Text("Отступ от окон", "Window gap"),
        desc: Text(
            "Расстояние от развёрнутого окна до нижнего дока в покое. Увеличенные значки могут перекрывать окно.",
            "Gap between a maximized window and the idle bottom dock. Magnified icons may overlap the window.",
        ),
        kind: Kind::Number(0, 48, 1),
    },
    Field {
        page: "dock",
        key: "dock.bottom_margin",
        name: Text("Нижний отступ", "Bottom margin"),
        desc: Text(
            "Расстояние от нижнего дока до края экрана в логических пикселях",
            "Distance from the bottom dock to the screen edge in logical pixels",
        ),
        kind: Kind::Number(0, 24, 1),
    },
    Field {
        page: "dock",
        key: "dock.hover.hold_to_bottom_edge",
        name: Text(
            "Сохранять наведение до края экрана",
            "Keep hover to screen edge",
        ),
        desc: Text(
            "Требуется поддержка композитора. Полоса под значком остаётся доступной для нажатий",
            "Requires compositor support. Clicks in the gap still reach the window below",
        ),
        kind: Kind::Toggle,
    },
    Field {
        page: "dock",
        key: "dock.auto_hide",
        name: Text("Автоматическое скрытие", "Auto-hide"),
        desc: Text(
            "Скрывать Dock, когда указатель вне панели",
            "Hide the dock when the pointer leaves it",
        ),
        kind: Kind::Toggle,
    },
    Field {
        page: "dock",
        key: "dock.show_delay_ms",
        name: Text("Задержка появления", "Show delay"),
        desc: Text(
            "Время перед показом Dock в миллисекундах",
            "Time before showing the dock, in milliseconds",
        ),
        kind: Kind::Number(0, 2000, 50),
    },
    Field {
        page: "dock",
        key: "dock.hide_delay_ms",
        name: Text("Задержка скрытия", "Hide delay"),
        desc: Text(
            "Время перед скрытием Dock в миллисекундах",
            "Time before hiding the dock, in milliseconds",
        ),
        kind: Kind::Number(100, 5000, 50),
    },
    Field {
        page: "dock",
        key: "dock.magnification",
        name: Text("Увеличение при наведении", "Magnify on hover"),
        desc: Text(
            "Увеличивать значки под указателем",
            "Enlarge icons under the pointer",
        ),
        kind: Kind::Toggle,
    },
    Field {
        page: "dock",
        key: "dock.hover.zoom_percent",
        name: Text("Уровень увеличения", "Magnification"),
        desc: Text(
            "Величина увеличения при наведении в процентах",
            "Magnification on hover, in percent",
        ),
        kind: Kind::Number(0, 100, 5),
    },
    Field {
        page: "dock",
        key: "dock.hover.radius_percent",
        name: Text("Радиус увеличения", "Magnification radius"),
        desc: Text(
            "Область влияния указателя в процентах от размера значка",
            "Pointer reach as a percentage of the icon size",
        ),
        kind: Kind::Number(25, 200, 5),
    },
    Field {
        page: "dock",
        key: "dock.hover.background_percent",
        name: Text("Расширение фона", "Background expansion"),
        desc: Text(
            "Расширение подложки при наведении в процентах",
            "Background expansion on hover, in percent",
        ),
        kind: Kind::Number(0, 25, 1),
    },
    Field {
        page: "dock",
        key: "dock.hover.grow_ms",
        name: Text("Время увеличения", "Grow duration"),
        desc: Text(
            "Длительность анимации в миллисекундах",
            "Animation duration in milliseconds",
        ),
        kind: Kind::Number(0, 1000, 25),
    },
    Field {
        page: "dock",
        key: "dock.hover.shrink_ms",
        name: Text("Время уменьшения", "Shrink duration"),
        desc: Text(
            "Длительность обратной анимации в миллисекундах",
            "Reverse animation duration in milliseconds",
        ),
        kind: Kind::Number(0, 1000, 25),
    },
    Field {
        page: "dock",
        key: "dock.hover.easing",
        name: Text("Кривая анимации", "Animation easing"),
        desc: Text(
            "Распределение скорости анимации",
            "Change in animation speed over time",
        ),
        kind: Kind::Choice(EASING),
    },
    Field {
        page: "dock",
        key: "dock.hover.cards_enabled",
        name: Text("Предпросмотр окон", "Window previews"),
        desc: Text(
            "Показывать карточки окон при наведении",
            "Show window preview cards on hover",
        ),
        kind: Kind::Toggle,
    },
    Field {
        page: "dock",
        key: "dock.hover.cards_show_delay_ms",
        name: Text("Задержка предпросмотра", "Preview show delay"),
        desc: Text(
            "Время перед показом карточек в миллисекундах",
            "Time before showing previews, in milliseconds",
        ),
        kind: Kind::Number(0, 2000, 50),
    },
    Field {
        page: "dock",
        key: "dock.hover.cards_hide_delay_ms",
        name: Text("Задержка скрытия предпросмотра", "Preview hide delay"),
        desc: Text(
            "Время перед скрытием карточек в миллисекундах",
            "Time before hiding previews, in milliseconds",
        ),
        kind: Kind::Number(0, 2000, 50),
    },
    Field {
        page: "dock",
        key: "dock.all_outputs",
        name: Text("Dock на всех экранах", "Dock on every display"),
        desc: Text(
            "Показывать Dock на каждом мониторе",
            "Show a dock on each monitor",
        ),
        kind: Kind::Toggle,
    },
    Field {
        page: "dock",
        key: "dock.current_output_only",
        name: Text("Окна текущего монитора", "Current display only"),
        desc: Text(
            "Фильтровать окна по монитору Dock",
            "Filter windows by the dock’s display",
        ),
        kind: Kind::Toggle,
    },
    Field {
        page: "dock",
        key: "dock.preferred_output",
        name: Text("Предпочитаемый монитор", "Preferred monitor"),
        desc: Text(
            "Имя выхода, например DP-1; пусто для автоматического выбора",
            "Output name such as DP-1; blank selects automatically",
        ),
        kind: Kind::String,
    },
    Field {
        page: "dock",
        key: "dock.show_utilities",
        name: Text("Корзина и приложения", "Trash & applications"),
        desc: Text(
            "Показывать служебные значки в Dock",
            "Show utility shortcuts in the dock",
        ),
        kind: Kind::Toggle,
    },
    Field {
        page: "dock",
        key: "dock.minimize_on_click",
        name: Text("Свернуть повторным нажатием", "Click to minimize"),
        desc: Text(
            "Сворачивать активное окно повторным щелчком",
            "Minimize the active window on a second click",
        ),
        kind: Kind::Toggle,
    },
    Field {
        page: "panel",
        key: "panel.transparency_percent",
        name: Text("Прозрачность панели", "Panel transparency"),
        desc: Text(
            "Прозрачность фона верхней панели в процентах",
            "Top panel background transparency, in percent",
        ),
        kind: Kind::Number(0, 100, 1),
    },
    Field {
        page: "panel",
        key: "panel.compact_tray",
        name: Text("Компактный трей", "Compact tray"),
        desc: Text(
            "Сократить интервалы значков системного трея",
            "Use smaller spacing between system tray icons",
        ),
        kind: Kind::Toggle,
    },
];
pub fn value<'a>(cfg: &'a toml::Value, key: &str) -> Option<&'a toml::Value> {
    // Empty colors are intentionally omitted by the versioned config serializer.
    static AUTO_COLOR: std::sync::LazyLock<toml::Value> =
        std::sync::LazyLock::new(|| toml::Value::String(String::new()));
    key.split('.').try_fold(cfg, |v, k| v.get(k)).or_else(|| {
        let parent = match key {
            "theme.accent" => "theme",
            "dock.background_color" => "dock",
            "panel.background_color" => "panel",
            _ => return None,
        };
        cfg.get(parent)?.as_table()?;
        Some(&*AUTO_COLOR)
    })
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn fields_match_actual_core_settings() {
        let cfg = toml::Value::try_from(mosaic_core::settings::Settings::default()).unwrap();
        let mut unique = std::collections::BTreeSet::new();
        for f in FIELDS {
            assert!(unique.insert(f.key));
            assert!(super::super::catalog::page(f.page).is_some());
            assert!(value(&cfg, f.key).is_some(), "missing {}", f.key);
        }
    }
}
