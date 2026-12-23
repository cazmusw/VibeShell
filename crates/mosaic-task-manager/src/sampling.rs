use crate::{
    locale::t,
    metrics,
    table::{self, Table},
    workbench::{Workspace, history::Recorder, model::interval, navigation::Page},
};
use gtk::{gio, glib, prelude::*};
pub(super) fn start(
    window: &gtk::ApplicationWindow,
    table: Table,
    work: Workspace,
    status: gtk::Label,
    speed: gtk::DropDown,
    pause: gtk::ToggleButton,
    refresh: gtk::Button,
) {
    let (wake, requests) = async_channel::bounded(1);
    let w = wake.clone();
    refresh.connect_clicked(move |_| {
        let _ = w.try_send(());
    });
    let w = wake.clone();
    let charts = work.charts.clone();
    pause.connect_toggled(move |b| {
        if b.is_active() {
            charts.break_history();
        }
        b.set_icon_name(if b.is_active() {
            "media-playback-start-symbolic"
        } else {
            "media-playback-pause-symbolic"
        });
        let label = if b.is_active() {
            t("Продолжить измерения", "Resume monitoring")
        } else {
            t("Приостановить измерения", "Pause monitoring")
        };
        b.set_tooltip_text(Some(label));
        b.update_property(&[gtk::accessible::Property::Label(label)]);
        if !b.is_active() {
            let _ = w.try_send(());
        }
    });
    let w = wake.clone();
    speed.connect_selected_notify(move |_| {
        let _ = w.try_send(());
    });
    window.connect_destroy(move |_| {
        wake.close();
    });
    let owner = window.downgrade();
    glib::spawn_future_local(async move {
        let mut sampler = metrics::Sampler::default();
        let mut recorder = Recorder::default();
        let mut first = true;
        let mut manual_request = true;
        let mut last_paint: Option<std::time::Instant> = None;
        while owner.upgrade().is_some() {
            let minimized = owner
                .upgrade()
                .and_then(|w| w.surface())
                .and_downcast::<gtk::gdk::Toplevel>()
                .is_some_and(|s| s.state().contains(gtk::gdk::ToplevelState::MINIMIZED));
            let history_page = work.page.get() == Page::History;
            let hist = work.record.is_active();
            let tcp = work.tcp.is_active();
            let drm = work.drm.is_active();
            let paint_interval = [250, 500, 1000, 2000]
                .get(work.repaint.selected() as usize)
                .copied()
                .unwrap_or(500);
            let paint = manual_request
                || last_paint.is_none_or(|t| {
                    t.elapsed() >= std::time::Duration::from_millis(paint_interval)
                });
            let epoch = work.epoch.get();
            let days = if work.days.selected() == 0 { 1 } else { 7 };

            if manual_request || !minimized {
                let result = gio::spawn_blocking(move || {
                    sampler.set_tcp_accounting(tcp);
                    sampler.set_drm_accounting(drm);
                    let load = sampler.sample();
                    let icons = first.then(table::icons);
                    let h = recorder.observe(hist, epoch, &sampler.rows);
                    let summary = (paint && history_page).then(|| recorder.summary(days, ""));
                    (sampler, recorder, load, icons, h, summary)
                })
                .await;
                if owner.upgrade().is_none() {
                    break;
                }
                let Ok((next, rec, load, icons, history_status, summary)) = result else {
                    status.set_text(t("Сбор данных прерван", "Sampling interrupted"));
                    break;
                };
                sampler = next;
                recorder = rec;
                first = false;
                if let Ok((load, _previous)) = load {
                    work.charts.update(&load.telemetry, paint);
                    if paint {
                        last_paint = Some(std::time::Instant::now());
                        work.charts.update_memory(load.memory);
                        let mem = load
                            .memory
                            .map(|(used, total)| {
                                crate::display_values::capacity(
                                    used.saturating_mul(1024),
                                    total.saturating_mul(1024),
                                )
                            })
                            .unwrap_or_else(|| "—".into());
                        let gpu = load
                            .gpu
                            .as_ref()
                            .map(|(n, b, _)| format!("{n}: {b}%"))
                            .unwrap_or_else(|| "—".into());
                        status.set_tooltip_text(Some(&format!("RAM {mem} · GPU {gpu}")));
                        table.update(&sampler.rows, icons);
                        work.update(&load.telemetry, &sampler.rows, summary.as_deref());
                        let text = if let Err(e) = history_status {
                            format!("{}: {e}", t("История не сохранена", "History not saved"))
                        } else {
                            format!(
                                "{}: {}   ·   {}",
                                t("Процессов", "Processes"),
                                sampler.rows.len(),
                                if pause.is_active() {
                                    t("Пауза", "Paused")
                                } else if interval(speed.selected()).is_none() {
                                    t("Вручную", "Manual")
                                } else {
                                    t("Мониторинг", "Monitoring")
                                }
                            )
                        };
                        if status.text().as_str() != text {
                            status.set_text(&text);
                        }
                    }
                } else {
                    status.set_text(t(
                        "Не удалось обновить процессы",
                        "Could not sample processes",
                    ));
                }
            }
            if pause.is_active() || interval(speed.selected()).is_none() {
                if requests.recv().await.is_err() {
                    break;
                }
                manual_request = true;
            } else {
                let delay = if minimized {
                    5000
                } else {
                    interval(speed.selected()).unwrap_or(1000)
                };
                manual_request =
                    futures_lite::future::or(async { requests.recv().await.is_ok() }, async {
                        glib::timeout_future(std::time::Duration::from_millis(delay)).await;
                        false
                    })
                    .await;
            }
        }
    });
}
