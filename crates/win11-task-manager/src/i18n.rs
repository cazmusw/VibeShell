//! Windows 11 Task Manager localization (Russian / English).

use std::sync::atomic::{AtomicU8, Ordering};

#[derive(Clone, Copy, PartialEq, Eq, Debug, serde::Serialize, serde::Deserialize)]
pub enum Lang {
    Ru,
    En,
}

static PREF: AtomicU8 = AtomicU8::new(0); // 0 = system, 1 = ru, 2 = en

pub fn set_pref(lang: Option<Lang>) {
    PREF.store(
        match lang {
            None => 0,
            Some(Lang::Ru) => 1,
            Some(Lang::En) => 2,
        },
        Ordering::Relaxed,
    );
}

pub fn lang() -> Lang {
    match PREF.load(Ordering::Relaxed) {
        1 => Lang::Ru,
        2 => Lang::En,
        _ => {
            static SYSTEM: std::sync::OnceLock<Lang> = std::sync::OnceLock::new();
            *SYSTEM.get_or_init(|| {
                let env = ["LC_ALL","LC_MESSAGES","LANG"].into_iter()
                    .find_map(|k|std::env::var(k).ok().filter(|v| !v.is_empty())).unwrap_or_default();
                if env.to_ascii_lowercase().starts_with("ru") {Lang::Ru} else {Lang::En}
            })
        }
    }
}

pub fn windows_count_phrase(n: usize) -> &'static str {
    if lang() == Lang::En {
        return "Windows processes";
    }
    let n = n % 100;
    if (11..=14).contains(&n) {
        "процессов Windows"
    } else {
        match n % 10 {
            1 => "процесс Windows",
            2..=4 => "процесса Windows",
            _ => "процессов Windows",
        }
    }
}

pub fn tr(key: &'static str) -> &'static str {
    let (ru, en) = STRINGS
        .iter()
        .find(|(k, _, _)| *k == key)
        .map(|(_, ru, en)| (*ru, *en))
        .unwrap_or(("", ""));
    if ru.is_empty() {
        return key;
    }
    match lang() {
        Lang::Ru => ru,
        Lang::En => en,
    }
}

const STRINGS: &[(&str, &str, &str)] = &[
    ("as_admin", "От имени администратора", "As administrator"),
    ("more", "Дополнительно", "More"),
    ("app_name", "Диспетчер задач", "Task Manager"),
    ("processes", "Процессы", "Processes"),
    ("performance", "Производительность", "Performance"),
    ("app_history", "История приложений", "App history"),
    ("startup", "Автозагрузка", "Startup apps"),
    ("users", "Пользователи", "Users"),
    ("details", "Подробности", "Details"),
    ("services", "Службы", "Services"),
    ("settings", "Параметры", "Settings"),
    ("run_new_task", "Выполнить новую задачу", "Run new task"),
    ("run_new_task_admin", "Выполнить новую задачу от имени администратора", "Run new task as administrator"),
    ("end_task", "Завершить задачу", "End task"),
    ("end_process_tree", "Завершить дерево процессов", "End process tree"),
    ("efficiency_mode", "Режим эффективности", "Efficiency mode"),
    ("efficiency_on", "Включить режим эффективности", "Turn on Efficiency mode"),
    ("efficiency_off", "Выключить режим эффективности", "Turn off Efficiency mode"),
    ("search", "Поиск", "Search"),
    ("search_processes", "Поиск процессов", "Search processes"),
    ("cancel", "Отмена", "Cancel"),
    ("ok", "ОК", "OK"),
    ("yes", "Да", "Yes"),
    ("no", "Нет", "No"),
    ("close", "Закрыть", "Close"),
    ("more_details", "Дополнительные сведения", "More details"),
    ("fewer_details", "Свернуть", "Fewer details"),
    ("open", "Открыть:", "Open:"),
    ("run_with_admin", "Создать эту задачу с правами администратора", "Create this task with administrative privileges"),
    ("run_error_title", "Не удалось запустить задачу", "Could not run the task"),
    ("end_confirm_title", "Завершить задачу?", "End task?"),
    ("end_confirm_body", "Завершение работы может привести к потере несохранённых данных. Продолжить?", "Ending this task may result in loss of unsaved data. Continue?"),
    ("tree_confirm_body", "Будут завершены выбранный процесс и все его дочерние процессы. Продолжить?", "The selected process and all of its child processes will be ended. Continue?"),
    ("error", "Ошибка", "Error"),
    ("properties", "Свойства", "Properties"),
    ("open_file_location", "Открыть расположение файла", "Open file location"),
    ("go_to_details", "Перейти к подробностям", "Go to details"),
    ("go_to_services", "Перейти к службам", "Go to services"),
    ("search_online", "Поиск в Интернете", "Search online"),
    ("set_priority", "Задать приоритет", "Set priority"),
    ("priority_low", "Низкий", "Low"),
    ("priority_below_normal", "Ниже обычного", "Below normal"),
    ("priority_normal", "Обычный", "Normal"),
    ("priority_above_normal", "Выше обычного", "Above normal"),
    ("priority_high", "Высокий", "High"),
    ("priority_realtime", "Реальное время", "Realtime"),
    ("general", "Общие", "General"),
    ("name", "Имя", "Name"),
    ("status", "Состояние", "Status"),
    ("cpu", "ЦП", "CPU"),
    ("memory", "Память", "Memory"),
    ("memory_private", "Память (частный рабочий набор)", "Memory (private working set)"),
    ("disk", "Диск", "Disk"),
    ("network", "Сеть", "Network"),
    ("gpu", "GPU", "GPU"),
    ("power_usage", "Энергопотребление", "Power usage"),
    ("pid", "PID", "PID"),
    ("user_name", "Имя пользователя", "User name"),
    ("description", "Описание", "Description"),
    ("publisher", "Издатель", "Publisher"),
    ("path", "Путь", "Path"),
    ("command_line", "Командная строка", "Command line"),
    ("started", "Запущен", "Started"),
    ("parent_pid", "Родительский PID", "Parent PID"),
    ("threads", "Потоки", "Threads"),
    ("handles", "Дескрипторы", "Handles"),
    ("cpu_time", "Время ЦП", "CPU time"),
    ("base_priority", "Базовый приоритет", "Base priority"),
    ("apps", "Приложения", "Apps"),
    ("background_processes", "Фоновые процессы", "Background processes"),
    ("windows_processes", "Процессы Windows", "Windows processes"),
    ("system_processes", "Системные процессы", "System processes"),
    ("processes_count", "процессов", "processes"),
    ("apps_count", "приложений", "apps"),
    ("running", "Выполняется", "Running"),
    ("stopped", "Остановлена", "Stopped"),
    ("suspended", "Приостановлен", "Suspended"),
    ("not_responding", "Не отвечает", "Not responding"),
    ("select_columns", "Выбрать столбцы", "Select columns"),
    ("reset_columns", "Сбросить столбцы", "Reset columns"),
    ("sort_ascending", "По возрастанию", "Sort ascending"),
    ("sort_descending", "По убыванию", "Sort descending"),
    ("up_time", "Время работы", "Up time"),
    ("speed", "Скорость", "Speed"),
    ("base_speed", "Базовая скорость", "Base speed"),
    ("sockets", "Сокеты", "Sockets"),
    ("cores", "Ядра", "Cores"),
    ("logical_processors", "Логические процессоры", "Logical processors"),
    ("virtualization", "Виртуализация", "Virtualization"),
    ("enabled", "Включено", "Enabled"),
    ("disabled", "Отключено", "Disabled"),
    ("in_use", "Используется", "In use"),
    ("available", "Доступно", "Available"),
    ("committed", "Выделено", "Committed"),
    ("cached", "В кэше", "Cached"),
    ("total", "Всего", "Total"),
    ("utilization", "Загрузка", "Utilization"),
    ("average", "Среднее", "Average"),
    ("active_time", "Активное время", "Active time"),
    ("read_speed", "Скорость чтения", "Read speed"),
    ("write_speed", "Скорость записи", "Write speed"),
    ("model", "Модель", "Model"),
    ("type", "Тип", "Type"),
    ("capacity", "Ёмкость", "Capacity"),
    ("send", "Отправка", "Send"),
    ("receive", "Приём", "Receive"),
    ("link_speed", "Скорость подключения", "Link speed"),
    ("ssid", "SSID", "SSID"),
    ("ipv4", "IPv4-адрес", "IPv4 address"),
    ("ipv6", "IPv6-адрес", "IPv6 address"),
    ("bytes_sent", "Отправлено байт", "Bytes sent"),
    ("bytes_received", "Получено байт", "Bytes received"),
    ("dedicated_gpu_memory", "Выделенная память GPU", "Dedicated GPU memory"),
    ("shared_gpu_memory", "Общая память GPU", "Shared GPU memory"),
    ("driver_version", "Версия драйвера", "Driver version"),
    ("seconds_60", "60 секунд", "60 seconds"),
    ("delete_usage_history", "Удалить журнал использования", "Delete usage history"),
    ("reset", "Сбросить", "Reset"),
    ("metered_network", "Тарифицируемая сеть", "Metered network"),
    ("tile_updates", "Обновления плиток", "Tile updates"),
    ("downloads", "Загрузки", "Downloads"),
    ("uploads", "Выгрузки", "Uploads"),
    ("startup_impact", "Влияние на запуск", "Startup impact"),
    ("startup_type", "Тип", "Type"),
    ("impact_high", "Высокое", "High"),
    ("impact_medium", "Среднее", "Medium"),
    ("impact_low", "Низкое", "Low"),
    ("impact_not_measured", "Не измерено", "Not measured"),
    ("enable", "Включить", "Enable"),
    ("disable", "Отключить", "Disable"),
    ("disconnect", "Отключить", "Disconnect"),
    ("sign_out", "Выйти", "Sign out"),
    ("start", "Запустить", "Start"),
    ("stop", "Остановить", "Stop"),
    ("restart", "Перезапустить", "Restart"),
    ("open_services", "Открыть службы", "Open Services"),
    ("group", "Группа", "Group"),
    ("appearance", "Оформление", "Appearance"),
    ("theme", "Тема", "Theme"),
    ("theme_light", "Светлая", "Light"),
    ("theme_dark", "Тёмная", "Dark"),
    ("theme_system", "Системная", "System"),
    ("accent_color", "Цвет акцента", "Accent color"),
    ("transparency", "Эффекты прозрачности", "Transparency effects"),
    ("update_speed", "Скорость обновления", "Update speed"),
    ("update_high", "Высокая", "High"),
    ("update_normal", "Обычная", "Normal"),
    ("update_low", "Низкая", "Low"),
    ("update_paused", "Пауза", "Paused"),
    ("default_page", "Начальная страница", "Default page"),
    ("language", "Язык", "Language"),
    ("system_language", "Системный", "System"),
    ("about", "О программе", "About"),
    ("refresh", "Обновить", "Refresh"),
    ("pause", "Пауза", "Pause"),
    ("resume", "Продолжить", "Resume"),
    ("n_a", "н/д", "n/a"),
    ("no_data", "Нет данных для отображения", "No data to display"),
    ("logical_processors_toggle", "Логические процессоры", "Logical processors"),
    ("show_gpu_column", "Показывать столбец GPU", "Show GPU column"),
    ("all_processes", "Все процессы", "All processes"),
    ("my_processes", "Мои процессы", "My processes"),
    ("column_name", "Имя", "Name"),
    ("column_status", "Состояние", "Status"),
    ("column_cpu", "ЦП", "CPU"),
    ("column_memory", "Память", "Memory"),
    ("column_disk", "Диск", "Disk"),
    ("column_network", "Сеть", "Network"),
    ("column_gpu", "GPU", "GPU"),
    ("column_publisher", "Издатель", "Publisher"),
    ("column_cpu_time", "Время ЦП", "CPU time"),
    ("column_priority", "Приоритет", "Priority"),
    ("column_iops", "Операций ввода-вывода", "I/O operations"),
    ("column_reads", "Чтение", "Reads"),
    ("column_writes", "Запись", "Writes"),
    ("swap_total", "Файл подкачки", "Swap"),
    ("mount", "Точка монтирования", "Mount point"),
    ("mhz", "МГц", "MHz"),
    ("mbps", "Мбит/с", "Mbps"),
    ("background_count", "фоновых процессов", "background processes"),
    ("windows_count", "процессов Windows", "Windows processes"),
    ("view", "Вид", "View"),
    ("manage_accounts", "Управление учётными записями", "Manage accounts"),
    ("switch_to", "Переключиться", "Switch to"),
    ("expand_all", "Развернуть все", "Expand all"),
    ("collapse_all", "Свернуть все", "Collapse all"),
    ("pause_updates", "Приостановить обновление", "Pause updates"),
    ("resume_updates", "Возобновить обновление", "Resume updates"),
    ("architecture", "Архитектура", "Architecture"),
    ("notifications", "Уведомления", "Notifications"),
    ("session", "Сеанс", "Session"),
    ("client_name", "Имя клиента", "Client name"),
    ("virtual_machine", "Виртуальная машина", "Virtual machine"),
    ("l1_cache", "Кэш L1", "L1 cache"),
    ("virtual_processors", "Виртуальные процессоры", "Virtual processors"),
    ("reset_settings", "Сбросить настройки", "Reset settings"),
    ("select_columns_hint", "Выберите столбцы, которые должны отображаться на странице «Подробности».", "Choose the columns to display on the Details page."),
    ("disconnect_confirm_title", "Отключить пользователя?", "Disconnect user?"),
    ("disconnect_confirm_body", "Сеанс пользователя будет заблокирован. Приложения останутся открыты. Продолжить?", "Lock this session and leave applications running?"),
    ("utilization_pct", "% загрузки", "% Utilization"),
    ("memory_utilization", "Использование памяти", "Memory utilization"),
    ("active_time_pct", "% активности", "% Active time"),
    ("throughput", "Пропускная способность", "Throughput"),
    ("accent_blue", "Синий", "Blue"),
    ("accent_purple", "Фиолетовый", "Purple"),
    ("accent_teal", "Бирюзовый", "Teal"),
    ("accent_orange", "Оранжевый", "Orange"),
    ("accent_pink", "Розовый", "Pink"),
    ("type_application", "Приложение", "Application"),
    ("type_background", "Фоновый процесс", "Background process"),
    ("not_available", "Недоступно", "Not available"),
    ("logical_processors_suffix", "Логические процессоры", "Logical processors"),
    ("overall_utilization", "Общая загрузка", "Overall utilization"),
    ("user", "Пользователь", "User"),
    ("id", "ИД", "ID"),
    ("console", "Консоль", "Console"),
    ("russian", "Русский", "Russian"),
    ("english", "Английский", "English"),
];
