use super::*;
use std::io::Read;
use std::os::unix::fs::OpenOptionsExt;

const LIMIT: usize = 65535;
fn validate(text: &str) -> io::Result<()> {
    if text.len() > LIMIT || text.contains("PK\u{5}\u{6}") || text.contains('\0') {
        Err(io::Error::other(t(
            "Комментарий превышает 65 535 байт или содержит недопустимые управляющие байты.",
            "Comment exceeds 65,535 bytes or contains prohibited control bytes.",
        )))
    } else {
        Ok(())
    }
}
fn read_comment(path: &Path, encoding: &'static str) -> io::Result<String> {
    let file = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags((rustix::fs::OFlags::NOFOLLOW | rustix::fs::OFlags::NONBLOCK).bits() as i32)
        .open(path)?;
    if !file.metadata()?.is_file() {
        return Err(io::Error::other(t(
            "Выберите обычный файл.",
            "Choose a regular file.",
        )));
    }
    let mut bytes = Vec::new();
    file.take(131073).read_to_end(&mut bytes)?;
    if bytes.len() > 131072 {
        return Err(io::Error::other(t(
            "Файл больше 128 КиБ.",
            "File exceeds 128 KiB.",
        )));
    }
    let (data, read) = glib::convert(&bytes, "UTF-8", encoding).map_err(io::Error::other)?;
    if read != bytes.len() {
        return Err(io::Error::other(t(
            "Неполная последовательность в выбранной кодировке.",
            "Incomplete sequence in the selected encoding.",
        )));
    }
    let text = std::str::from_utf8(&data)
        .map_err(io::Error::other)?
        .trim_start_matches('\u{feff}')
        .to_owned();
    validate(&text)?;
    Ok(text)
}
pub(super) fn form(page: &gtk::Box, win: &gtk::Window) -> gtk::TextBuffer {
    let editor = gtk::TextView::builder()
        .wrap_mode(gtk::WrapMode::WordChar)
        .vexpand(true)
        .build();
    editor.update_property(&[gtk::accessible::Property::Label(t(
        "Текст комментария ZIP",
        "ZIP comment text",
    ))]);
    let scroll = gtk::ScrolledWindow::builder()
        .min_content_height(100)
        .child(&editor)
        .vexpand(true)
        .build();
    field(page, t("Комментарий архива", "Archive comment"), &scroll);
    let status = note("");
    let counter = status.clone();
    editor.buffer().connect_changed(move |text| {
        let v = text.text(&text.start_iter(), &text.end_iter(), false);
        counter.set_label(&format!("{} / 65 535 B (UTF-8)", v.len()));
    });
    let enc = gtk::DropDown::from_strings(&["UTF-8", "Windows-1251", "UTF-16LE", "UTF-16BE"]);
    field(
        page,
        t("Кодировка загружаемого файла", "Source file encoding"),
        &enc,
    );
    let load = action(t(
        "Загрузить комментарий из файла…",
        "Load comment from file…",
    ));
    page.append(&load);
    page.append(&status);
    page.append(&note(t("Выше показан точный текст, который будет записан в ZIP в UTF-8. Исходный текстовый файл не меняется.", "The text above previews the UTF-8 comment written to ZIP. The original text file is not changed.")));
    let buffer = editor.buffer();
    let out = buffer.clone();
    let top = win.clone();
    load.connect_clicked(move |_| {
        let encoding = ["UTF-8", "WINDOWS-1251", "UTF-16LE", "UTF-16BE"][enc.selected() as usize];
        let top = top.clone();
        let out = out.clone();
        let initial = out.text(&out.start_iter(), &out.end_iter(), false);
        glib::spawn_future_local(async move {
            let choose = gtk::FileDialog::builder()
                .title(t("Файл комментария", "Comment file"))
                .build();
            let Ok(file) = choose.open_future(Some(&top)).await else {
                return;
            };
            let Some(path) = file.path() else { return };
            match gio::spawn_blocking(move || read_comment(&path, encoding)).await {
                Ok(Ok(s)) if out.text(&out.start_iter(), &out.end_iter(), false) == initial => {
                    out.set_text(&s)
                }
                Ok(Ok(_)) => notify_error(
                    &top,
                    t(
                        "Текст изменился. Загрузка отменена.",
                        "Comment changed; import cancelled.",
                    ),
                ),
                Ok(Err(e)) => notify_error(&top, &e.to_string()),
                Err(_) => notify_error(
                    &top,
                    t("Не удалось прочитать файл.", "Could not read the file."),
                ),
            }
        });
    });
    buffer
}
pub(super) fn value(buffer: &gtk::TextBuffer) -> io::Result<String> {
    let s = buffer
        .text(&buffer.start_iter(), &buffer.end_iter(), false)
        .to_string();
    validate(&s)?;
    Ok(s)
}
