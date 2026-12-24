use super::*;
use std::io::Cursor;
enum Preview {
    Text(String),
    Image(u32, u32, Vec<u8>, String),
}
fn prepare(a: &Path, m: &Path, pass: Option<&str>, c: &AtomicBool) -> io::Result<Preview> {
    let e = w::selected(a, m, pass, c)?;
    let label = format!(
        "{} · {} B",
        e.path,
        e.size.map_or_else(|| "?".into(), |n| n.to_string())
    );
    let (head, trunc) = w::member_bytes(a, &e, pass, c, w::TEXT_LIMIT, true)?;
    let pdf = head.starts_with(b"%PDF-");
    let img = image::guess_format(&head).ok().filter(|v| {
        matches!(
            v,
            image::ImageFormat::Png
                | image::ImageFormat::Jpeg
                | image::ImageFormat::WebP
                | image::ImageFormat::Gif
        )
    });
    if pdf || img.is_some() {
        let bytes = if trunc {
            w::member_bytes(a, &e, pass, c, w::MEDIA_LIMIT, false)?.0
        } else {
            head
        };
        let bytes = if pdf {
            w::pdf_first_page(&bytes, c)?
        } else {
            bytes
        };
        let mut r = image::ImageReader::new(Cursor::new(bytes)).with_guessed_format()?;
        let mut lim = image::Limits::default();
        lim.max_image_width = Some(4096);
        lim.max_image_height = Some(4096);
        lim.max_alloc = Some(64 * 1024 * 1024);
        r.limits(lim);
        let thumb = r
            .decode()
            .map_err(io::Error::other)?
            .thumbnail(800, 600)
            .to_rgba8();
        return Ok(Preview::Image(
            thumb.width(),
            thumb.height(),
            thumb.into_raw(),
            label,
        ));
    }
    let utf8 = match std::str::from_utf8(&head) {
        Ok(s) => Some(s),
        Err(e) if trunc && e.error_len().is_none() => {
            std::str::from_utf8(&head[..e.valid_up_to()]).ok()
        }
        Err(_) => None,
    };
    if let Some(s) = utf8
        && !s
            .chars()
            .any(|c| c.is_control() && !matches!(c, '\n' | '\r' | '\t'))
    {
        return Ok(Preview::Text(format!(
            "{label}\n{}\n\n{s}",
            if trunc {
                t("Первые 256 КиБ", "First 256 KiB")
            } else {
                t(
                    "Текст без выполнения кода",
                    "Plain text; code is not executed",
                )
            }
        )));
    }
    Ok(Preview::Text(format!(
        "{label}\n{}\n{}: {}\nCRC32: {}",
        t(
            "Для этого типа доступен просмотр метаданных.",
            "Metadata preview only for this type."
        ),
        t("Метод", "Method"),
        e.method.as_deref().unwrap_or("—"),
        e.crc32.map_or_else(|| "—".into(), |n| format!("{n:08x}"))
    )))
}
pub(super) fn form(p: &Page, a: PathBuf, m: PathBuf, depth: usize, nested: Nested, action: &str) {
    if action == "edit" {
        let run = button(&p.buttons, t("Открыть текст", "Open text"));
        let q = p.clone();
        run.connect_clicked(move |_| {
            let (a, m) = (a.clone(), m.clone());
            let parent = q.window.clone();
            q.run(
                move |c| {
                    let e = w::selected(&a, &m, None, c)?;
                    w::EditSession::start_at(
                        &a,
                        &e,
                        None,
                        c,
                        Some(
                            &std::env::var_os("XDG_STATE_HOME")
                                .map(PathBuf::from)
                                .filter(|p| p.is_absolute())
                                .unwrap_or_else(|| glib::home_dir().join(".local/state"))
                                .join("mosaic-archive/edit-recovery"),
                        ),
                    )
                },
                move |edit| edit::open(&parent, edit),
            );
        });
        run.emit_clicked();
        return;
    }
    let view = button(&p.buttons, t("Просмотреть", "Preview"));
    let q = p.clone();
    let aa = a.clone();
    let mm = m.clone();
    view.connect_clicked(move |_| {
        let a = aa.clone();
        let m = mm.clone();
        let pass = secret(&q.password);
        let output = q.clone();
        q.run(
            move |c| prepare(&a, &m, pw(&pass), c),
            move |v| match v {
                Preview::Text(s) => {
                    output.image.set_visible(false);
                    report(&output.text, &s)
                }
                Preview::Image(w, h, b, label) => {
                    let texture = gdk::MemoryTexture::new(
                        w as i32,
                        h as i32,
                        gdk::MemoryFormat::R8g8b8a8,
                        &glib::Bytes::from_owned(b),
                        w as usize * 4,
                    );
                    output.image.set_paintable(Some(&texture));
                    output.image.set_alternative_text(Some(&label));
                    output.image.set_visible(true);
                    report(&output.text, &label);
                }
            },
        );
    });
    let nested_btn = button(
        &p.buttons,
        t("Как вложенный архив", "Open as nested archive"),
    );
    nested_btn.set_sensitive(depth < w::NESTED_DEPTH);
    let q = p.clone();
    nested_btn.connect_clicked(move |_| {
        let a = a.clone();
        let m = m.clone();
        let pass = secret(&q.password);
        let cb = nested.clone();
        let scratch = DIALOGS
            .with(|v| v.borrow().upgrade())
            .and_then(|d| d.viewer_temp());
        q.run(
            move |c| {
                let e = w::selected(&a, &m, pw(&pass), c)?;
                w::open_nested_at(&a, &e, depth, pw(&pass), c, scratch.as_deref())
            },
            move |(dir, path, label)| cb(dir, path, label),
        );
    });
    if action == "nested" {
        nested_btn.emit_clicked()
    } else {
        view.emit_clicked()
    }
}
