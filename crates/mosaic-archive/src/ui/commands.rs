use super::tr;
pub type Command = (
    &'static str,
    &'static str,
    &'static str,
    &'static str,
    &'static str,
);
pub const COMMANDS: &[Command] = &[
    (
        "drag-copy",
        "Подготовить перетаскивание…",
        "Prepare drag copy…",
        "edit-copy-symbolic",
        "",
    ),
    (
        "sync",
        "Синхронизировать ZIP…",
        "Synchronize ZIP…",
        "view-refresh-symbolic",
        "",
    ),
    (
        "copy-member",
        "Копировать в архив…",
        "Copy to archive…",
        "edit-copy-symbolic",
        "",
    ),
    (
        "mkdir",
        "Новая папка…",
        "New archive folder…",
        "folder-new-symbolic",
        "",
    ),
    (
        "create",
        "Создать архив…",
        "Create archive…",
        "document-new-symbolic",
        "<Control>n",
    ),
    (
        "open",
        "Открыть архив…",
        "Open archive…",
        "document-open-symbolic",
        "<Control>o",
    ),
    (
        "open-folder",
        "Открыть папку…",
        "Open folder…",
        "folder-open-symbolic",
        "",
    ),
    (
        "recent",
        "Недавние архивы…",
        "Recent archives…",
        "document-open-recent-symbolic",
        "",
    ),
    (
        "close",
        "Закрыть вкладку",
        "Close archive",
        "window-close-symbolic",
        "<Control>w",
    ),
    (
        "new-tab",
        "Новая вкладка",
        "New tab",
        "tab-new-symbolic",
        "<Control>t",
    ),
    (
        "reopen",
        "Вернуть вкладку",
        "Reopen tab",
        "edit-undo-symbolic",
        "<Control><Shift>t",
    ),
    (
        "detach",
        "В отдельное окно",
        "Move tab to new window",
        "window-new-symbolic",
        "",
    ),
    (
        "next-tab",
        "Следующая вкладка",
        "Next tab",
        "go-next-symbolic",
        "<Control>Page_Down",
    ),
    (
        "prev-tab",
        "Предыдущая вкладка",
        "Previous tab",
        "go-previous-symbolic",
        "<Control>Page_Up",
    ),
    (
        "exit",
        "Закрыть окно",
        "Exit",
        "application-exit-symbolic",
        "<Control><Shift>w",
    ),
    (
        "select-drive",
        "Выбрать диск…",
        "Select drive…",
        "drive-harddisk",
        "",
    ),
    (
        "invert-selection",
        "Инвертировать выделение",
        "Invert selection",
        "edit-select-all-symbolic",
        "<Control>i",
    ),
    ("comment", "Комментарий", "Comment", "document-edit", ""),
    ("sfx", "SFX", "SFX", "application-x-executable", ""),
    (
        "themes",
        "Темы…",
        "Themes…",
        "preferences-desktop-theme",
        "",
    ),
    (
        "toolbar-options",
        "Панель инструментов…",
        "Toolbar…",
        "preferences-desktop",
        "",
    ),
    (
        "file-list-options",
        "Список файлов…",
        "File list…",
        "view-list-details",
        "",
    ),
    (
        "shortcuts",
        "Сочетания клавиш…",
        "Keyboard shortcuts…",
        "preferences-desktop-keyboard",
        "",
    ),
    (
        "saved-locations",
        "Сохранённые расположения…",
        "Saved locations…",
        "folder-bookmark",
        "",
    ),
    ("add", "Добавить", "Add", "list-add-symbolic", ""),
    (
        "extract",
        "Извлечь",
        "Extract To",
        "folder-download-symbolic",
        "",
    ),
    ("test", "Проверить", "Test", "emblem-ok-symbolic", ""),
    (
        "preview",
        "Просмотреть",
        "View",
        "document-preview-symbolic",
        "F3",
    ),
    (
        "unlock",
        "Открыть с паролем…",
        "Open with password…",
        "changes-prevent-symbolic",
        "",
    ),
    (
        "edit",
        "Редактировать копию…",
        "Edit a copy…",
        "document-edit-symbolic",
        "",
    ),
    (
        "remove",
        "Удалить",
        "Delete",
        "user-trash-symbolic",
        "Delete",
    ),
    (
        "rename",
        "Переименовать…",
        "Rename…",
        "edit-rename-symbolic",
        "F2",
    ),
    ("find", "Найти", "Find", "edit-find-symbolic", ""),
    (
        "filter",
        "Фильтр по имени",
        "Filter by name",
        "edit-find-symbolic",
        "<Control>f",
    ),
    (
        "advanced",
        "Расширенный поиск…",
        "Advanced search…",
        "system-search-symbolic",
        "<Control><Shift>f",
    ),
    (
        "refresh",
        "Обновить",
        "Refresh",
        "view-refresh-symbolic",
        "F5",
    ),
    (
        "select-all",
        "Выделить всё",
        "Select all",
        "edit-select-all-symbolic",
        "<Control>a",
    ),
    (
        "copy",
        "Копировать пути",
        "Copy paths",
        "edit-copy-symbolic",
        "<Control>c",
    ),
    (
        "paste",
        "Добавить файлы из буфера…",
        "Add files from clipboard…",
        "edit-paste-symbolic",
        "<Control>v",
    ),
    (
        "wizard",
        "Мастер",
        "Wizard",
        "applications-utilities-symbolic",
        "",
    ),
    (
        "info",
        "Сведения",
        "Info",
        "dialog-information-symbolic",
        "<Alt>Return",
    ),
    (
        "convert",
        "Конвертировать",
        "Convert",
        "document-save-as-symbolic",
        "",
    ),
    (
        "repair",
        "Восстановить",
        "Repair",
        "tools-check-spelling-symbolic",
        "",
    ),
    (
        "batch",
        "Пакетное создание…",
        "Batch creation…",
        "view-list-symbolic",
        "",
    ),
    (
        "batch-extract",
        "Пакетное извлечение…",
        "Batch extraction…",
        "folder-download-symbolic",
        "",
    ),
    ("compare", "Сравнить…", "Compare…", "view-dual-symbolic", ""),
    (
        "checksum",
        "Контрольные суммы…",
        "Checksums…",
        "emblem-important-symbolic",
        "",
    ),
    (
        "benchmark",
        "Тест производительности…",
        "Benchmark…",
        "speedometer-symbolic",
        "",
    ),
    (
        "jobs",
        "Фоновые операции",
        "Background operations",
        "view-list-symbolic",
        "",
    ),
    (
        "bookmark",
        "Добавить в избранное",
        "Add to favorites",
        "starred-symbolic",
        "",
    ),
    (
        "favorites",
        "Избранные архивы…",
        "Manage favorites…",
        "user-bookmarks-symbolic",
        "",
    ),
    (
        "settings",
        "Общие параметры…",
        "Settings…",
        "preferences-system-symbolic",
        "",
    ),
    (
        "profiles",
        "Профили сжатия…",
        "Compression profiles…",
        "document-properties-symbolic",
        "",
    ),
    (
        "interface",
        "Интерфейс и клавиатура…",
        "Interface and shortcuts…",
        "preferences-desktop-display-symbolic",
        "",
    ),
    (
        "help",
        "Краткое руководство",
        "Help contents",
        "help-browser-symbolic",
        "F1",
    ),
    (
        "formats",
        "Форматы и зависимости",
        "Formats and libraries",
        "package-x-generic-symbolic",
        "",
    ),
    (
        "about",
        "О приложении",
        "About Mosaic Archive Manager",
        "help-about-symbolic",
        "",
    ),
    (
        "address",
        "Ввести путь",
        "Enter location",
        "go-jump-symbolic",
        "<Control>l",
    ),
    (
        "copy-address",
        "Копировать адрес",
        "Copy location",
        "edit-copy-symbolic",
        "",
    ),
    ("back", "Назад", "Back", "go-previous-symbolic", "<Alt>Left"),
    (
        "forward",
        "Вперёд",
        "Forward",
        "go-next-symbolic",
        "<Alt>Right",
    ),
    ("up", "Вверх", "Up", "go-up-symbolic", "<Alt>Up"),
    (
        "root",
        "Корень архива",
        "Archive root",
        "go-home-symbolic",
        "",
    ),
    (
        "tree",
        "Дерево каталогов",
        "Directory tree",
        "view-list-tree-symbolic",
        "F9",
    ),
    (
        "details",
        "Панель сведений",
        "Details pane",
        "sidebar-show-right-symbolic",
        "F8",
    ),
    (
        "look",
        "Оформление Mosaic…",
        "Mosaic appearance…",
        "preferences-desktop-theme-symbolic",
        "",
    ),
    (
        "associations",
        "Приложения по умолчанию…",
        "File associations…",
        "preferences-system-symbolic",
        "",
    ),
];
pub fn meta(id: &str) -> Option<&'static Command> {
    COMMANDS.iter().find(|c| c.0 == id)
}
pub fn title(id: &str) -> &'static str {
    meta(id).map(|c| tr(c.1, c.2)).unwrap_or("")
}
fn menu_title(id: &str) -> &'static str {
    match id {
        "add" => tr("Добавить файлы в архив", "Add files to archive"),
        "extract" => tr("Извлечь файлы", "Extract files"),
        "test" => tr("Проверить файлы архива", "Test archived files"),
        "preview" => tr("Просмотреть файл", "View file"),
        "remove" => tr("Удалить файлы", "Delete files"),
        "rename" => tr("Переименовать файл…", "Rename file…"),
        "find" => tr("Найти файлы", "Find files"),
        "info" => tr("Информация об архиве", "Archive information"),
        "convert" => tr("Конвертация архивов", "Convert archives"),
        "repair" => tr("Восстановить архив", "Repair archive"),
        "comment" => tr("Комментарий к архиву", "Archive comment"),
        "sfx" => tr(
            "Создать SFX-архив (движок не поддерживает)",
            "Create SFX archive (engine does not support)",
        ),
        _ => title(id),
    }
}
pub fn menu() -> gtk::gio::Menu {
    let menu = gtk::gio::Menu::new();
    for (ru, en, sections) in [
        (
            "Файл",
            "File",
            &[
                "open open-folder select-drive close recent create unlock",
                "new-tab reopen detach next-tab prev-tab",
                "exit",
            ][..],
        ),
        (
            "Команды",
            "Commands",
            &[
                "add extract test preview remove rename find select-all invert-selection",
                "mkdir edit copy-member drag-copy sync refresh",
                "advanced filter copy paste",
                "back forward up root address copy-address",
            ][..],
        ),
        (
            "Инструменты",
            "Tools",
            &[
                "wizard info convert repair benchmark comment sfx",
                "batch batch-extract compare checksum",
                "jobs",
            ][..],
        ),
        (
            "Избранное",
            "Favorites",
            &["bookmark favorites saved-locations"][..],
        ),
        (
            "Настройки",
            "Options",
            &[
                "settings themes toolbar-options file-list-options associations",
                "profiles interface tree details",
            ][..],
        ),
        ("Справка", "Help", &["help shortcuts formats about"][..]),
    ] {
        let sub = gtk::gio::Menu::new();
        for group in sections {
            let sec = gtk::gio::Menu::new();
            for cmd in group.split_whitespace() {
                let item =
                    gtk::gio::MenuItem::new(Some(menu_title(cmd)), Some(&format!("win.{cmd}")));
                if let Some(meta) = meta(cmd) {
                    item.set_icon(&gtk::gio::ThemedIcon::new(meta.3));
                }
                sec.append_item(&item);
            }
            sub.append_section(None, &sec);
        }
        menu.append_submenu(Some(tr(ru, en)), &sub);
    }
    menu
}
