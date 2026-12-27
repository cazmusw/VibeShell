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
        id: "nixos",
        name: Text("Конфигурация NixOS", "NixOS configuration"),
        desc: Text(
            "Файлы, параметры и пересборка выбранного компьютера",
            "Source files, settings and rebuild for the selected host",
        ),
        words: "flake nixos-config host modules nix исходники исходный код пересборка настройки конфигурация rebuild diff source editor",
    },
    Page {
        category: "system",
        id: "control-center",
        name: Text("Центр управления", "Control center"),
        desc: Text(
            "Быстрые действия и настройки устройств",
            "Quick actions and device settings",
        ),
        words: "quick settings быстрые",
    },
    Page {
        category: "system",
        id: "brightness",
        name: Text("Яркость", "Brightness"),
        desc: Text(
            "Подсветка подключённых экранов",
            "Connected display backlights",
        ),
        words: "яркость экран backlight monitor",
    },
    Page {
        category: "system",
        id: "temperatures",
        name: Text("Температуры", "Temperatures"),
        desc: Text(
            "Показания датчиков и история CPU",
            "Hardware sensors and CPU history",
        ),
        words: "температура датчики cpu thermal sensor",
    },
    Page {
        category: "system",
        id: "media",
        name: Text("Медиа", "Media"),
        desc: Text(
            "Проигрыватели и управление воспроизведением",
            "Media players and playback controls",
        ),
        words: "музыка mpris проигрыватель music",
    },
    Page {
        category: "apps",
        id: "archive",
        name: Text("Архиватор", "Archive Manager"),
        desc: Text(
            "Форматы, профили сжатия, извлечение и фоновые операции",
            "Formats, compression profiles, extraction and background operations",
        ),
        words: "архиватор архивация 7z ZIP TAR профиль потоки распаковка archive compression extraction jobs format",
    },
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
        name: Text("Управление приложениями", "Manage applications"),
        desc: Text(
            "Установка, удаление и обновление пакетов",
            "Install, remove and update packages",
        ),
        words: "программы приложения пакеты установка удаление обновления packages applications install remove update",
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
            "Язык Mosaic, язык системы NixOS и форматы сеанса",
            "Mosaic language, NixOS system locale and session formats",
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
        category: "system",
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
    Page {
        category: "system",
        id: "multitasking",
        name: Text("Многозадачность", "Multitasking"),
        desc: Text("Окна и обзор процессов", "Windows and process overview"),
        words: "переключение task switch processes",
    },
    Page {
        category: "devices",
        id: "pointer",
        name: Text("Мышь и тачпад", "Mouse & touchpad"),
        desc: Text(
            "Параметры указателя и жестов рабочего стола",
            "Desktop pointer and gesture preferences",
        ),
        words: "natural scroll scrolling click sensitivity gestures",
    },
    Page {
        category: "devices",
        id: "keyboard",
        name: Text("Клавиатура", "Keyboard"),
        desc: Text(
            "Повтор клавиш и системные сочетания",
            "Key repeat and desktop shortcuts",
        ),
        words: "раскладки shortcuts layout",
    },
    Page {
        category: "network",
        id: "proxy",
        name: Text("Прокси", "Proxy"),
        desc: Text(
            "Прокси приложений GLib и сетевые параметры сеанса",
            "Proxy for GLib apps and session network settings",
        ),
        words: "PAC HTTP HTTPS SOCKS",
    },
    Page {
        category: "network",
        id: "dns",
        name: Text("DNS и маршруты", "DNS & routes"),
        desc: Text(
            "Диагностика разрешения имён и IP-маршрутизации",
            "Name resolution and IP routing diagnostics",
        ),
        words: "resolvectl IP DNS gateway",
    },
    Page {
        category: "personalization",
        id: "wallpaper-performance",
        name: Text("Производительность обоев", "Wallpaper performance"),
        desc: Text(
            "Доставка кадров и нагрузка декодера по мониторам",
            "Frame delivery and decoder load per monitor",
        ),
        words: "FPS CPU RSS FFmpeg wallpaper engine обои нагрузка",
    },
    Page {
        category: "personalization",
        id: "effects",
        name: Text("Эффекты интерфейса", "Interface effects"),
        desc: Text(
            "Движение и возможности композитора",
            "Motion and compositor capabilities",
        ),
        words: "blur mica transparency animation скорость анимация размытие",
    },
    Page {
        category: "desktop",
        id: "launcher",
        name: Text("Меню приложений", "Application menu"),
        desc: Text(
            "Каталог запуска и закреплённые приложения",
            "Application launcher and pinned apps",
        ),
        words: "пуск launcher pins",
    },
    Page {
        category: "desktop",
        id: "shortcuts",
        name: Text("Клавиши и жесты", "Shortcuts & gestures"),
        desc: Text(
            "Сочетания клавиш и жесты композитора",
            "Compositor key bindings and gestures",
        ),
        words: "клавиша touchpad keyboard",
    },
    Page {
        category: "desktop",
        id: "context-menus",
        name: Text("Контекстные меню", "Context menus"),
        desc: Text(
            "Команды окон и поведение рабочего стола",
            "Window actions and desktop behavior",
        ),
        words: "right click menu окно",
    },
    Page {
        category: "apps",
        id: "file-types",
        name: Text("Ассоциации файлов", "File associations"),
        desc: Text(
            "Обработчики типов файлов и интернет-ссылок",
            "Programs for documents and web links",
        ),
        words: "mime pdf html png web browser mail",
    },
    Page {
        category: "accounts",
        id: "users",
        name: Text("Пользователи и вход", "Users & sign-in"),
        desc: Text(
            "Локальные учётные записи и аватар",
            "Local accounts and profile picture",
        ),
        words: "avatar user account",
    },
    Page {
        category: "time",
        id: "region",
        name: Text("Регион и форматы", "Region & formats"),
        desc: Text(
            "Региональные настройки и формат времени",
            "Regional settings and clock format",
        ),
        words: "locale date clock keyboard layout",
    },
    Page {
        category: "accessibility",
        id: "reading",
        name: Text("Текст и указатель", "Text & pointer"),
        desc: Text(
            "Размер текста и курсора в совместимых приложениях",
            "Text size and cursor size for supported applications",
        ),
        words: "масштаб курсор font size text contrast accessibility",
    },
    Page {
        category: "accessibility",
        id: "visual-alerts",
        name: Text("Визуальные уведомления", "Visual alerts"),
        desc: Text(
            "Визуальные сигналы и история уведомлений",
            "Visual bell and notification history",
        ),
        words: "вспышка flash bell",
    },
    Page {
        category: "privacy",
        id: "activity",
        name: Text("История активности", "Activity history"),
        desc: Text(
            "Хранение списка недавних файлов и использования приложений",
            "Recent files and application usage preferences",
        ),
        words: "приватность privacy recents",
    },
    Page {
        category: "privacy",
        id: "sensors",
        name: Text("Камера и микрофон", "Camera & microphone"),
        desc: Text(
            "Доступ к устройствам и геолокации",
            "Device and location permissions",
        ),
        words: "камера микрофон геолокация location privacy",
    },
    Page {
        category: "privacy",
        id: "security",
        name: Text("Безопасность системы", "System security"),
        desc: Text(
            "Состояние защиты и блокировки сеанса",
            "System security and session lock",
        ),
        words: "безопасность security confinement",
    },
    Page {
        category: "developer",
        id: "components",
        name: Text("Компоненты сеанса", "Session components"),
        desc: Text(
            "Статус и перезапуск управляемых служб Mosaic",
            "Inspect and restart managed Mosaic services",
        ),
        words: "restart renderer debugging перезапуск",
    },
    Page {
        category: "developer",
        id: "rendering",
        name: Text("Параметры рендеринга", "Renderer information"),
        desc: Text(
            "Активный бэкенд графики и параметры сеанса",
            "Graphics backend and session settings",
        ),
        words: "wayland renderer gtk experimental debug gpu graphics amd radeon nvidia intel видеокарта графика",
    },
];
pub use mosaic_shell_tools::settings::desktop_profile::available_schema;
pub struct DesktopField {
    pub page: &'static str,
    pub schema: &'static str,
    pub key: &'static str,
    pub widget: &'static str,
    pub name: Text,
    pub desc: Text,
}
pub const DESKTOP_FIELDS: &[DesktopField] = &[
    DesktopField {
        page: "reading",
        schema: "org.gnome.desktop.interface",
        key: "text-scaling-factor",
        widget: "system:org.gnome.desktop.interface:text-scaling-factor",
        name: Text("Масштаб текста GTK", "GTK text scale"),
        desc: Text(
            "Увеличение и уменьшение размера текста",
            "Enlarge or reduce text",
        ),
    },
    DesktopField {
        page: "reading",
        schema: "org.gnome.desktop.interface",
        key: "cursor-size",
        widget: "system:org.gnome.desktop.interface:cursor-size",
        name: Text("Размер курсора", "Cursor size"),
        desc: Text("Указатель мыши", "Mouse pointer size"),
    },
    DesktopField {
        page: "fonts",
        schema: "org.gnome.desktop.interface",
        key: "font-name",
        widget: "system:org.gnome.desktop.interface:font-name",
        name: Text("Системный шрифт GTK", "GTK system font"),
        desc: Text("Гарнитура и кегль", "Typeface and point size"),
    },
    DesktopField {
        page: "fonts",
        schema: "org.gnome.desktop.interface",
        key: "icon-theme",
        widget: "system:org.gnome.desktop.interface:icon-theme",
        name: Text("Тема значков GTK", "GTK icon theme"),
        desc: Text("Набор значков рабочего стола", "Desktop icon pack"),
    },
    DesktopField {
        page: "fonts",
        schema: "org.gnome.desktop.interface",
        key: "cursor-theme",
        widget: "system:org.gnome.desktop.interface:cursor-theme",
        name: Text("Тема курсора GTK", "GTK cursor theme"),
        desc: Text("Набор указателей", "Pointer theme"),
    },
    DesktopField {
        page: "motion",
        schema: "org.gnome.desktop.a11y.interface",
        key: "high-contrast",
        widget: "system:org.gnome.desktop.a11y.interface:high-contrast",
        name: Text("Высокая контрастность GTK", "GTK high contrast"),
        desc: Text("Контрастность темы GTK", "GTK theme contrast"),
    },
    DesktopField {
        page: "activity",
        schema: "org.gnome.desktop.privacy",
        key: "remember-recent-files",
        widget: "system:org.gnome.desktop.privacy:remember-recent-files",
        name: Text("Запоминать недавние файлы", "Remember recent files"),
        desc: Text("История файлов", "Document history"),
    },
    DesktopField {
        page: "activity",
        schema: "org.gnome.desktop.privacy",
        key: "remember-app-usage",
        widget: "system:org.gnome.desktop.privacy:remember-app-usage",
        name: Text(
            "История использования приложений",
            "Application usage history",
        ),
        desc: Text(
            "Запоминать использование приложений",
            "Remember application usage",
        ),
    },
    DesktopField {
        page: "proxy",
        schema: "org.gnome.system.proxy",
        key: "mode",
        widget: "system:org.gnome.system.proxy:mode",
        name: Text("Режим прокси", "Proxy mode"),
        desc: Text(
            "Автоматическое или ручное подключение",
            "Automatic or manual proxy",
        ),
    },
    DesktopField {
        page: "proxy",
        schema: "org.gnome.system.proxy",
        key: "autoconfig-url",
        widget: "system:org.gnome.system.proxy:autoconfig-url",
        name: Text("Адрес файла PAC", "PAC file URL"),
        desc: Text(
            "Автоматическая конфигурация прокси",
            "Automatic proxy settings",
        ),
    },
    DesktopField {
        page: "proxy",
        schema: "org.gnome.system.proxy.http",
        key: "host",
        widget: "system:org.gnome.system.proxy.http:host",
        name: Text("Хост HTTP", "HTTP host"),
        desc: Text("Параметры прокси", "Proxy settings"),
    },
    DesktopField {
        page: "proxy",
        schema: "org.gnome.system.proxy.http",
        key: "port",
        widget: "system:org.gnome.system.proxy.http:port",
        name: Text("Порт HTTP", "HTTP port"),
        desc: Text("Параметры прокси", "Proxy settings"),
    },
    DesktopField {
        page: "proxy",
        schema: "org.gnome.system.proxy.https",
        key: "host",
        widget: "system:org.gnome.system.proxy.https:host",
        name: Text("Хост HTTPS", "HTTPS host"),
        desc: Text("Параметры прокси", "Proxy settings"),
    },
    DesktopField {
        page: "proxy",
        schema: "org.gnome.system.proxy.https",
        key: "port",
        widget: "system:org.gnome.system.proxy.https:port",
        name: Text("Порт HTTPS", "HTTPS port"),
        desc: Text("Параметры прокси", "Proxy settings"),
    },
    DesktopField {
        page: "proxy",
        schema: "org.gnome.system.proxy.socks",
        key: "host",
        widget: "system:org.gnome.system.proxy.socks:host",
        name: Text("Хост SOCKS", "SOCKS host"),
        desc: Text("Параметры прокси", "Proxy settings"),
    },
    DesktopField {
        page: "proxy",
        schema: "org.gnome.system.proxy.socks",
        key: "port",
        widget: "system:org.gnome.system.proxy.socks:port",
        name: Text("Порт SOCKS", "SOCKS port"),
        desc: Text("Параметры прокси", "Proxy settings"),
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
    // Synonym groups are deliberately narrow. Multi-token queries still
    // require a match for every token, even when RU/EN are mixed.
    const ALIASES: &[&[&str]] = &[
        &["wifi", "wi-fi", "вайфай", "wlan", "беспроводн"],
        &["bluetooth", "блютуз", "bluez"],
        &["monitor", "display", "монитор", "экран"],
        &["volume", "громкост", "звук", "audio", "sound"],
        &["pointer", "cursor", "указател", "курсор"],
        &["wallpaper", "обои", "background"],
        &["theme", "темы", "тема", "оформлен"],
        &["colour", "color", "цвет"],
        &["night", "ночн"],
        &["scale", "scaling", "zoom", "масштаб"],
        &["opacity", "прозрачност", "непрозрачност"],
        &["animation", "анимац", "motion", "движен"],
        &["shortcut", "hotkey", "сочетан", "горячие"],
        &["dock", "док"],
        &["battery", "аккумулятор", "батаре"],
        &["notific", "уведомлен"],
    ];
    query.split_whitespace().all(|word| {
        hay.contains(word)
            || ALIASES.iter().any(|group| {
                group.iter().any(|a| word.starts_with(a)) && group.iter().any(|a| hay.contains(a))
            })
    })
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
        assert!(matches("курсоры colour", &["pointer color"]));
        assert!(matches("вайфай", &["Wi-Fi networks"]));
        assert!(!matches("курсоры аппаратный", &["pointer color"]));
    }
}
