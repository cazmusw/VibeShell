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
        "Close tab",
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
        "Close window",
        "application-exit-symbolic",
        "<Control><Shift>w",
    ),
    ("add", "Добавить", "Add", "list-add-symbolic", ""),
    (
        "extract",
        "Извлечь",
        "Extract",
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
    ("find", "Найти", "Find", "edit-find-symbolic", "<Control>f"),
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
        "Information",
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
        "Recover",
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
        "General settings…",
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
        "Quick guide",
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
    ("about", "О приложении", "About", "help-about-symbolic", ""),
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
        "Default applications…",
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
pub fn menu() -> gtk::gio::Menu {
    let menu = gtk::gio::Menu::new();
    for (ru, en, sections) in [
        (
            "Файл",
            "File",
            &[
                "create open open-folder recent unlock",
                "new-tab close reopen detach next-tab prev-tab",
                "exit",
            ][..],
        ),
        (
            "Команды",
            "Commands",
            &[
                "add mkdir extract test preview edit copy-member drag-copy remove rename sync refresh",
                "find advanced select-all copy paste",
                "back forward up root address copy-address",
            ][..],
        ),
        (
            "Инструменты",
            "Tools",
            &[
                "wizard convert batch batch-extract compare checksum repair benchmark",
                "jobs",
            ][..],
        ),
        ("Избранное", "Favorites", &["bookmark favorites"][..]),
        (
            "Настройки",
            "Settings",
            &[
                "settings profiles interface tree details",
                "look associations",
            ][..],
        ),
        ("Справка", "Help", &["help formats about"][..]),
    ] {
        let sub = gtk::gio::Menu::new();
        for group in sections {
            let sec = gtk::gio::Menu::new();
            for cmd in group.split_whitespace() {
                sec.append(Some(title(cmd)), Some(&format!("win.{cmd}")))
            }
            sub.append_section(None, &sec);
        }
        menu.append_submenu(Some(tr(ru, en)), &sub);
    }
    menu
}
