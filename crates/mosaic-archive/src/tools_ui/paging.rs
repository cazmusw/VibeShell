use super::*;
use std::cell::Cell;

pub(super) fn form(p: &Page, archive: PathBuf) {
    p.box_.append(&note(t("Отдельный индекс заголовков libarchive: до 2 млн записей и 256 МиБ на диске (включая запас свободного места). Это снимок для просмотра: содержимое не распаковывается. Закрытие удаляет приватный индекс.", "Separate libarchive header index: at most 2 million entries, 256 MiB on disk, with free-space reserve. This is a read-only snapshot, not an extraction. Closing discards the private index.")));
    let filter = entry(
        &p.box_,
        t(
            "Путь содержит (с учётом регистра)",
            "Member path contains (case-sensitive)",
        ),
    );
    filter.set_max_length(256);
    let build = button(&p.buttons, t("Построить индекс", "Build index"));
    let first = button(&p.buttons, t("Показать с начала", "Show from start"));
    let prev = button(&p.buttons, t("Назад", "Previous"));
    let next = button(&p.buttons, t("Вперёд", "Next"));
    for b in [&first, &prev, &next] {
        b.set_sensitive(false);
    }
    let index = Rc::new(RefCell::new(None::<Arc<backend::PagedCatalog>>));
    let history = Rc::new(RefCell::new(Vec::<u64>::new()));
    let cursor = Rc::new(Cell::new(0_u64));
    let more = Rc::new(Cell::new(None::<u64>));
    let query = Rc::new(RefCell::new(String::new()));
    let render = {
        let p = p.clone();
        let index = index.clone();
        let history = history.clone();
        let cursor = cursor.clone();
        let more = more.clone();
        let prev = prev.clone();
        let next = next.clone();
        let query = query.clone();
        Rc::new(move |start: u64| {
            let Some(db) = index.borrow().clone() else {
                return;
            };
            let text = p.text.clone();
            let cur = cursor.clone();
            let m = more.clone();
            let prev = prev.clone();
            let next = next.clone();
            let h = history.clone();
            let q = query.borrow().clone();
            let total = db.total;
            let format = db.format.clone();
            p.run(
                move |c| db.page(start, &q, c),
                move |page| {
                    let mut lines = vec![format!(
                        "{format} · {}: {total}. {}: {}.",
                        t("Всего записей", "Total headers"),
                        t("На странице", "On page"),
                        page.entries.len()
                    )];
                    for e in page.entries {
                        lines.push(format!(
                            "{} · {} · {} · {}",
                            e.id + 1,
                            e.path,
                            e.kind,
                            e.size.map_or_else(|| "—".into(), |s| format!("{s} B"))
                        ));
                    }
                    report(&text, &lines.join("\n"));
                    cur.set(start);
                    m.set(page.next);
                    prev.set_sensitive(!h.borrow().is_empty());
                    next.set_sensitive(page.next.is_some());
                },
            );
        })
    };
    let q = p.clone();
    let result = index.clone();
    let render_initial = render.clone();
    let f = first.clone();
    let b = build.clone();
    build.connect_clicked(move |_| {
        let a = archive.clone();
        let pass = secret(&q.password);
        let index = result.clone();
        let f = f.clone();
        let b = b.clone();
        let render = render_initial.clone();
        q.run(
            move |c| backend::PagedCatalog::build(&a, pw(&pass), c),
            move |db| {
                index.replace(Some(Arc::new(db)));
                b.set_sensitive(false);
                f.set_sensitive(true);
                render(0);
            },
        );
    });
    let r = render.clone();
    let h = history.clone();
    let pending = p.active.clone();
    first.connect_clicked(move |_| {
        if pending.borrow().is_some() {
            return;
        }
        h.borrow_mut().clear();
        query.replace(filter.text().to_string());
        r(0);
    });
    let r = render.clone();
    let h = history.clone();
    let pending = p.active.clone();
    next.connect_clicked(move |_| {
        if pending.borrow().is_some() {
            return;
        }
        if let Some(n) = more.get() {
            h.borrow_mut().push(cursor.get());
            r(n);
        }
    });
    let pending = p.active.clone();
    prev.connect_clicked(move |_| {
        if pending.borrow().is_some() {
            return;
        }
        if let Some(n) = history.borrow_mut().pop() {
            render(n);
        }
    });
}
