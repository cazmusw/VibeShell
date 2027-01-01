//! Process properties; optional privileged/private measurements are requested only
//! for the selected tab, under the current identity and without raising privileges.
use crate::{
    display_values::{mem, pct, rate},
    locale::t,
    processes::{self, Process},
    workbench::text_view,
};
use gtk::{gio, glib, prelude::*};
use std::io;

fn resources(p: &Process) -> String {
    let pair = |r: Option<(u64, u64)>| {
        r.map_or_else(|| "—".into(), |(r, w)| format!("{} / {}", rate(r), rate(w)))
    };
    format!(
        "{}: {}\n{}: {}\nRSS: {}\nVM: {}\n{}: {}\n{}: {}",
        t("ЦП · доля всей машины", "CPU · whole-machine share"),
        pct(p.cpu),
        t("ЦП · 100% на ядро", "CPU · 100% per core"),
        pct(p.cpu_core),
        mem(p.rss_kib),
        mem(p.vm_kib),
        t("Диск · чтение / запись", "Disk · read / write"),
        pair(p.read_write_bps),
        t(
            "Наблюдаемый TCP · приём / передача (не весь трафик)",
            "Observed TCP · receive / send (not all traffic)"
        ),
        pair(p.tcp_bps)
    )
}
fn load(index: u32, p: &Process) -> io::Result<String> {
    let id = p.identity;
    if !processes::same_identity(id) {
        return Err(io::Error::from(io::ErrorKind::NotFound));
    }
    let text = match index {
        1 => {
            let mut s = resources(p);
            if p.own {
                match processes::selected_memory(id) {
                    Ok((pss, private)) => s.push_str(&format!(
                        "\nPSS: {}\nPrivate_Clean + Private_Dirty: {}",
                        mem(pss),
                        mem(private)
                    )),
                    Err(e) => {
                        s.push_str(&format!("\nPSS / Private_Clean + Private_Dirty: — ({e})"))
                    }
                }
            } else {
                s.push_str(t(
                    "\nPSS: только для своих процессов.",
                    "\nPSS: own processes only.",
                ));
            }
            s
        }
        2..=4 => {
            let vals = match index {
                2 => processes::open_files(id)?,
                3 => processes::connections(id)?,
                _ => processes::environment_summary(id)?,
            };
            if vals.is_empty() {
                t("Записей нет.", "No entries.").into()
            } else {
                vals.join("\n")
            }
        }
        _ => {
            let srv = processes::confirmed_service(id)?;
            format!(
                "{}\n{}",
                srv.unit,
                if srv.system {
                    t("Системная служба", "System service")
                } else {
                    t("Служба пользователя", "User service")
                }
            )
        }
    };
    if !processes::same_identity(id) {
        return Err(io::Error::from(io::ErrorKind::NotFound));
    }
    Ok(text)
}
pub(super) fn show(win: &gtk::ApplicationWindow, p: &Process, general: &str) {
    let dialog = gtk::Window::builder()
        .transient_for(win)
        .modal(true)
        .default_width(680)
        .default_height(440)
        .title(format!(
            "{} · {} · PID {}",
            t("Свойства", "Properties"),
            p.name,
            p.identity.pid
        ))
        .build();
    dialog.add_css_class("mosaic-surface");
    let tabs = gtk::Notebook::new();
    tabs.set_scrollable(true);
    let mut labels = Vec::new();
    for title in [
        t("Общие", "General"),
        t("Ресурсы", "Resources"),
        t("Файлы", "Files"),
        t("Соединения", "Connections"),
        t("Окружение", "Environment"),
        t("Служба", "Service"),
    ] {
        let (scroll, label) = text_view();
        if labels.is_empty() {
            label.set_text(general);
        }
        tabs.append_page(&scroll, Some(&gtk::Label::new(Some(title))));
        labels.push(label.downgrade());
    }
    let p = p.clone();
    let token = std::rc::Rc::new(std::cell::Cell::new(0u64));
    tabs.connect_switch_page(move |_, _, index| {
        let ticket = token.get().wrapping_add(1);
        token.set(ticket);
        if index == 0 {
            return;
        }
        let Some(label) = labels.get(index as usize).and_then(|l| l.upgrade()) else {
            return;
        };
        label.set_text(t("Чтение…", "Reading…"));
        let weak = label.downgrade();
        let p = p.clone();
        let token = token.clone();
        glib::spawn_future_local(async move {
            let res = gio::spawn_blocking(move || load(index, &p)).await;
            if token.get() != ticket {
                return;
            }
            if let Some(l) = weak.upgrade() {
                let text = match res {
                    Ok(Ok(s)) => s,
                    Ok(Err(e)) => format!("{}: {e}", t("Недоступно", "Unavailable")),
                    _ => t("Чтение прервано", "Reading interrupted").into(),
                };
                l.set_text(&text);
            }
        });
    });
    let body = gtk::Box::new(gtk::Orientation::Vertical, 6);
    body.append(&tabs);
    let close = gtk::Button::with_label(t("Закрыть", "Close"));
    close.set_halign(gtk::Align::End);
    let weak = dialog.downgrade();
    close.connect_clicked(move |_| {
        if let Some(d) = weak.upgrade() {
            d.close()
        }
    });
    body.append(&close);
    dialog.set_child(Some(&body));
    dialog.present();
}
