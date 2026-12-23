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
pub const FIELDS: &[Field] = &[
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
