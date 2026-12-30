use super::*;
use crate::backend::MemberSelection;

pub(super) struct SelectionForm {
    include: gtk::Entry,
    exclude: gtk::Entry,
    flat: gtk::CheckButton,
    skip_temp: gtk::CheckButton,
    start: gtk::Entry,
    end: gtk::Entry,
}

impl SelectionForm {
    pub(super) fn new(files: &gtk::Box, time: &gtk::Box) -> Self {
        let area = group(files, t("Отбор файлов", "File selection"));
        let include = gtk::Entry::new();
        let exclude = gtk::Entry::new();
        for (box_, label) in [
            (&include, t("Включить по маске", "Include masks")),
            (&exclude, t("Исключить по маске", "Exclude masks")),
        ] {
            box_.set_max_length(2048);
            field(&area, label, box_);
        }
        area.append(&note(t("До 32 масок через «;». Например: *.txt;*.md. Маска с / сравнивается с полным путём внутри архива. Регистр учитывается.", "Up to 32 masks separated by semicolons, e.g. *.txt;*.md. A mask containing / matches the entire member path. Matching is case-sensitive.")));
        let flat = gtk::CheckButton::with_label(t(
            "Без путей (совпадающие имена остановят создание)",
            "Store without paths (duplicate names stop creation)",
        ));
        let skip_temp = gtk::CheckButton::with_label(t(
            "Исключить временные файлы (*~, *.tmp, .#*, ~$*)",
            "Exclude temporary files (*~, *.tmp, .#*, ~$*)",
        ));
        area.append(&flat);
        area.append(&skip_temp);
        let start = gtk::Entry::new();
        let end = gtk::Entry::new();
        for (box_, label) in [
            (
                &start,
                t("Изменены с даты (UTC)", "Modified on or after (UTC)"),
            ),
            (&end, t("Изменены по дату (UTC)", "Modified through (UTC)")),
        ] {
            box_.set_max_length(10);
            box_.set_placeholder_text(Some("YYYY-MM-DD"));
            field(time, label, box_);
        }
        time.append(&note(t("Пустая граница не ограничивает период. Отбирается время изменения исходного файла; дата рождения доступна не на всех файловых системах.", "Leave either boundary empty for an open interval. Selection uses source modification time; birth time is not available on all filesystems.")));
        Self {
            include,
            exclude,
            flat,
            skip_temp,
            start,
            end,
        }
    }
    pub(super) fn get(&self) -> io::Result<MemberSelection> {
        fn masks(entry: &gtk::Entry) -> io::Result<Vec<String>> {
            let masks: Vec<_> = entry
                .text()
                .split(';')
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
                .collect();
            if masks.len() > 32
                || masks
                    .iter()
                    .any(|s| s.len() > 256 || s.chars().any(char::is_control))
            {
                return Err(io::Error::other(t(
                    "Не более 32 масок по 256 байт.",
                    "Use at most 32 masks, no more than 256 bytes each.",
                )));
            }
            Ok(masks)
        }
        fn date(entry: &gtk::Entry, through: bool) -> io::Result<Option<i64>> {
            let text = entry.text();
            if text.trim().is_empty() {
                return Ok(None);
            }
            let date = glib::DateTime::from_iso8601(
                &format!(
                    "{}T{}Z",
                    text.trim(),
                    if through { "23:59:59" } else { "00:00:00" }
                ),
                None,
            )
            .map_err(|_| {
                io::Error::other(t(
                    "Дата должна иметь вид ГГГГ-ММ-ДД.",
                    "Use a date in YYYY-MM-DD format.",
                ))
            })?;
            Ok(Some(date.to_unix()))
        }
        let modified_from = date(&self.start, false)?;
        let modified_through = date(&self.end, true)?;
        if modified_from
            .zip(modified_through)
            .is_some_and(|(lo, hi)| lo > hi)
        {
            return Err(io::Error::other(t(
                "Конец периода раньше начала.",
                "The end date precedes the start date.",
            )));
        }
        Ok(MemberSelection {
            include: masks(&self.include)?,
            exclude: masks(&self.exclude)?,
            flat: self.flat.is_active(),
            skip_temporary: self.skip_temp.is_active(),
            modified_from,
            modified_through,
        })
    }
}
