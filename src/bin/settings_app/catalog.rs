//! Bilingual searchable settings routes. The two languages are indexed together.
#[derive(Clone, Copy)]
pub struct Text(pub &'static str, pub &'static str);
#[derive(Clone, Copy)]
pub struct Category {
    pub id: &'static str,
    pub name: Text,
    pub desc: Text,
    pub icon: &'static str,
}
#[derive(Clone, Copy)]
pub struct Page {
    pub category: &'static str,
    pub id: &'static str,
    pub name: Text,
    pub desc: Text,
    pub words: &'static str,
}
pub const CATEGORIES: &[Category] = &[
    Category {
        id: "home",
        name: Text("Главная", "Home"),
        desc: Text(
            "Обзор компьютера и быстрые действия",
            "Device overview and quick actions",
        ),
        icon: "user-home-symbolic",
    },
    Category {
        id: "system",
        name: Text("Система", "System"),
        desc: Text(
            "Мониторы, звук, питание и ресурсы",
            "Displays, sound, power and resources",
        ),
        icon: "computer-symbolic",
    },
    Category {
        id: "devices",
        name: Text("Bluetooth и устройства", "Bluetooth & devices"),
        desc: Text("Подключения и периферия", "Connections and peripherals"),
        icon: "bluetooth-symbolic",
    },
    Category {
        id: "network",
        name: Text("Сеть и Интернет", "Network & internet"),
        desc: Text(
            "Подключения и передача данных",
            "Connections and data usage",
        ),
        icon: "network-wired-symbolic",
    },
    Category {
        id: "personalization",
        name: Text("Персонализация", "Personalization"),
        desc: Text(
            "Темы, обои и внешний вид",
            "Themes, wallpapers and appearance",
        ),
        icon: "preferences-desktop-appearance-symbolic",
    },
    Category {
        id: "desktop",
        name: Text("Рабочий стол и оболочка", "Desktop & shell"),
        desc: Text("Dock, панели и окна", "Dock, panels and windows"),
        icon: "user-desktop-symbolic",
    },
    Category {
        id: "apps",
        name: Text("Приложения", "Apps"),
        desc: Text(
            "Программы, автозапуск и типы файлов",
            "Programs, startup and file types",
        ),
        icon: "view-app-grid-symbolic",
    },
    Category {
        id: "accounts",
        name: Text("Учётные записи", "Accounts"),
        desc: Text("Пользователь и сеанс", "User and session"),
        icon: "avatar-default-symbolic",
    },
    Category {
        id: "time",
        name: Text("Время и язык", "Time & language"),
        desc: Text("Время, регион и раскладки", "Time, region and keyboards"),
        icon: "preferences-system-time-symbolic",
    },
    Category {
        id: "accessibility",
        name: Text("Специальные возможности", "Accessibility"),
        desc: Text(
            "Читаемость, движение и управление",
            "Readability, motion and input",
        ),
        icon: "preferences-desktop-accessibility-symbolic",
    },
    Category {
        id: "privacy",
        name: Text("Конфиденциальность и безопасность", "Privacy & security"),
        desc: Text(
            "Разрешения и защита сеанса",
            "Permissions and session security",
        ),
        icon: "security-high-symbolic",
    },
    Category {
        id: "updates",
        name: Text("Обновления", "Updates"),
        desc: Text(
            "Установленная версия и поколения системы",
            "Installed version and system generations",
        ),
        icon: "software-update-available-symbolic",
    },
    Category {
        id: "developer",
        name: Text("Для разработчиков", "For developers"),
        desc: Text(
            "Диагностика, журналы и конфигурация",
            "Diagnostics, logs and configuration",
        ),
        icon: "utilities-terminal-symbolic",
    },
];
pub const PAGES: &[Page] = &[
    Page {
        category: "system",
        id: "display",
        name: Text("Дисплей", "Display"),
        desc: Text(
            "Мониторы, геометрия, масштаб и частота",
            "Monitor geometry, scale and refresh rate",
        ),
        words: "экран разрешение monitor screen resolution DPI HDR VRR",
    },
    Page {
        category: "system",
        id: "audio",
        name: Text("Звук", "Sound"),
        desc: Text(
            "Аудиоустройства, громкость и выход",
            "Audio devices, volume and output",
        ),
        words: "громкость динамик микрофон volume microphone speakers",
    },
    Page {
        category: "system",
        id: "notifications",
        name: Text("Уведомления", "Notifications"),
        desc: Text("Баннеры и режим без звука", "Banners and quiet mode"),
        words: "баннеры тишина do not disturb",
    },
    Page {
        category: "system",
        id: "power",
        name: Text("Питание", "Power"),
        desc: Text(
            "Уровень заряда и профиль производительности",
            "Battery charge and power profile",
        ),
        words: "батарея battery energy",
    },
    Page {
        category: "system",
        id: "storage",
        name: Text("Память и накопители", "Storage"),
        desc: Text(
            "Смонтированные диски и свободное место",
            "Mounted drives and available space",
        ),
        words: "диски диск capacity disks filesystem",
    },
    Page {
        category: "system",
        id: "performance",
        name: Text("Производительность", "Performance"),
        desc: Text(
            "Процессы и использование ресурсов",
            "Processes and resource usage",
        ),
        words: "процессор память cpu memory task manager многозадачность",
    },
    Page {
        category: "system",
        id: "about",
        name: Text("Сведения о системе", "About this device"),
        desc: Text(
            "ОС, процессор, память и имя компьютера",
            "OS, processor, memory and device name",
        ),
        words: "система модель hardware computer",
    },
    Page {
        category: "devices",
        id: "bluetooth",
        name: Text("Bluetooth", "Bluetooth"),
        desc: Text(
            "Подключение и сопряжение устройств",
            "Connect and pair devices",
        ),
        words: "блютуз наушники pairing headphones",
    },
    Page {
        category: "devices",
        id: "input",
        name: Text("Мышь и клавиатура", "Mouse & keyboard"),
        desc: Text(
            "Устройства ввода и параметры сеанса",
            "Input devices and session preferences",
        ),
        words: "touchpad pointer мышь клавиатура тачпад принтер USB",
    },
    Page {
        category: "devices",
        id: "printers",
        name: Text("Принтеры", "Printers"),
        desc: Text(
            "Очереди печати и принтер по умолчанию",
            "Print queues and default printer",
        ),
        words: "печать очереди cups print",
    },
    Page {
        category: "devices",
        id: "usb",
        name: Text("USB-устройства", "USB devices"),
        desc: Text(
            "Устройства, обнаруженные ядром Linux",
            "Devices reported by the Linux kernel",
        ),
        words: "usb peripheral подключенные",
    },
    Page {
        category: "network",
        id: "wifi",
        name: Text("Wi-Fi", "Wi-Fi"),
        desc: Text(
            "Беспроводные сети и доступные адаптеры",
            "Wireless networks and adapters",
        ),
        words: "вафля беспроводное соединение WLAN wireless",
    },
    Page {
        category: "network",
        id: "connections",
        name: Text("Ethernet и VPN", "Ethernet & VPN"),
        desc: Text(
            "Профили подключения и IP-настройки",
            "Connection profiles and IP settings",
        ),
        words: "DNS proxy прокси маршруты IP проводная ethernet vpn",
    },
    Page {
        category: "network",
        id: "traffic",
        name: Text("Использование данных", "Data usage"),
        desc: Text(
            "Получено и отправлено по сетевым интерфейсам",
            "Bytes received and sent by interface",
        ),
        words: "трафик network counters bytes",
    },
    Page {
        category: "personalization",
        id: "theme",
        name: Text("Цвета и темы", "Colors & themes"),
        desc: Text(
            "Тема Mosaic, акцент и внешний вид значков",
            "Mosaic theme, accent and icon appearance",
        ),
        words: "светлая тёмная dark light automatic accent color font",
    },
    Page {
        category: "personalization",
        id: "wallpaper",
        name: Text("Фон рабочего стола", "Wallpaper"),
        desc: Text(
            "Изображения, живые обои и библиотека Workshop",
            "Images, live wallpapers and the Workshop library",
        ),
        words: "обои фон заставка Wallpaper Engine Steam workshop",
    },
    Page {
        category: "personalization",
        id: "fonts",
        name: Text("Шрифты и курсор", "Fonts & cursor"),
        desc: Text(
            "Доступные шрифты и оформление GTK",
            "Available fonts and GTK appearance",
        ),
        words: "типографика курсоры темы icons fonts cursor",
    },
    Page {
        category: "desktop",
        id: "dock",
        name: Text("Dock", "Dock"),
        desc: Text(
            "Положение, значки и появление Dock",
            "Position, icons and Dock behavior",
        ),
        words: "панель закреплённых dock magnification hover положение",
    },
    Page {
        category: "desktop",
        id: "panel",
        name: Text("Панель задач", "Taskbar"),
        desc: Text(
            "Прозрачность, порядок элементов и системный трей",
            "Opacity, element order and system tray",
        ),
        words: "верхняя панель часы календарь indicators clock tray",
    },
    Page {
        category: "desktop",
        id: "workspaces",
        name: Text("Рабочие пространства и окна", "Workspaces & windows"),
        desc: Text(
            "Настройки композитора и параметры окон",
            "Compositor configuration and window behavior",
        ),
        words: "жесты горячие клавиши shortcuts gestures desktop labwc",
    },
    Page {
        category: "apps",
        id: "installed",
        name: Text("Установленные приложения", "Installed apps"),
        desc: Text(
            "Каталог приложений текущего сеанса",
            "Application catalog for the current session",
        ),
        words: "программы launcher launch list installed",
    },
    Page {
        category: "apps",
        id: "defaults",
        name: Text("Приложения по умолчанию", "Default applications"),
        desc: Text("Обработчики веб-адресов и файлов", "Web and file handlers"),
        words: "браузер MIME ассоциации browser email html pdf",
    },
    Page {
        category: "apps",
        id: "startup",
        name: Text("Автозагрузка", "Startup apps"),
        desc: Text(
            "Пользовательские записи автозапуска XDG",
            "User XDG autostart entries",
        ),
        words: "запуск startup autostart automatic",
    },
    Page {
        category: "accounts",
        id: "account",
        name: Text("Пользователь и сеанс", "User & session"),
        desc: Text(
            "Имя учётной записи, аватар и параметры сеанса",
            "Account name, avatar and session settings",
        ),
        words: "пользователь аккаунт login session",
    },
    Page {
        category: "time",
        id: "datetime",
        name: Text("Дата и время", "Date & time"),
        desc: Text(
            "Местное время, часовой пояс и синхронизация",
            "Local time, time zone and synchronization",
        ),
        words: "часовой пояс time zone NTP date",
    },
    Page {
        category: "time",
        id: "language",
        name: Text("Язык и регион", "Language & region"),
        desc: Text(
            "Язык интерфейса и форматы текущего сеанса",
            "Display language and current session formats",
        ),
        words: "языки раскладки locale keyboard language",
    },
    Page {
        category: "accessibility",
        id: "motion",
        name: Text("Движение и читаемость", "Motion & readability"),
        desc: Text(
            "Уменьшение движения и системные средства доступности",
            "Reduce motion and system accessibility tools",
        ),
        words: "доступность контраст масштаб текст reduce motion high contrast text scaling",
    },
    Page {
        category: "privacy",
        id: "permissions",
        name: Text("Разрешения приложений", "App permissions"),
        desc: Text(
            "Разрешения порталов приложений при поддержке Flatpak",
            "Application portal permissions when supported by Flatpak",
        ),
        words: "camera location webcam микрофон камера геолокация sandbox portal",
    },
    Page {
        category: "privacy",
        id: "lock",
        name: Text("Блокировка экрана", "Screen lock"),
        desc: Text("Защита текущего сеанса", "Protect the current session"),
        words: "security lock безопасность экран блокировка",
    },
    Page {
        category: "updates",
        id: "versions",
        name: Text("Версии и история", "Versions & history"),
        desc: Text(
            "Версия Mosaic и поколения установленной системы",
            "Mosaic version and installed system generations",
        ),
        words: "канал обновлений rollback generation update",
    },
    Page {
        category: "developer",
        id: "diagnostics",
        name: Text("Диагностика оболочки", "Shell diagnostics"),
        desc: Text(
            "Состояние Wayland и системных компонентов",
            "Wayland and component status",
        ),
        words: "doctor renderer debug restart IPC тест",
    },
    Page {
        category: "developer",
        id: "logs",
        name: Text("Журналы", "Logs"),
        desc: Text(
            "Последние диагностические записи Mosaic",
            "Recent Mosaic diagnostic entries",
        ),
        words: "журнал события logs events",
    },
    Page {
        category: "developer",
        id: "configuration",
        name: Text("Конфигурация и восстановление", "Configuration & recovery"),
        desc: Text(
            "Экспорт, импорт, сброс и резервная копия",
            "Export, import, reset and recovery",
        ),
        words: "toml config backup reset восстановить сброс резервная копия",
    },
];
pub fn category(id: &str) -> Option<&'static Category> {
    CATEGORIES.iter().find(|c| c.id == id)
}
pub fn page(id: &str) -> Option<&'static Page> {
    PAGES.iter().find(|p| p.id == id)
}
pub fn matches(query: &str, fields: &[&str]) -> bool {
    let hay = fields.join(" ").to_lowercase().replace('ё', "е");
    let query = query.to_lowercase().replace('ё', "е");
    query.split_whitespace().all(|word| hay.contains(word))
}
pub fn page_matches(p: &Page, q: &str) -> bool {
    let c = category(p.category).unwrap();
    matches(
        q,
        &[
            c.name.0, c.name.1, p.name.0, p.name.1, p.desc.0, p.desc.1, p.words,
        ],
    )
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn routes_are_unique_and_reachable() {
        let mut ids = std::collections::BTreeSet::new();
        for c in CATEGORIES {
            assert!(ids.insert(c.id));
        }
        for p in PAGES {
            assert!(category(p.category).is_some());
            assert!(ids.insert(p.id));
            assert!(!p.name.0.is_empty() && !p.name.1.is_empty());
        }
    }
    #[test]
    fn cross_language_search() {
        let p = page("display").unwrap();
        assert!(page_matches(p, "экран monitor"));
        assert!(!page_matches(p, "printer"));
    }
}
