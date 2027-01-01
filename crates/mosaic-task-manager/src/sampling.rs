use crate::{
    locale::t,
    metrics,
    table::{self, Table},
    workbench::{Workspace, history::Recorder, model::interval, navigation::Page},
};
use gtk::{gio, glib, prelude::*};
#[path = "sampling/gate.rs"]
mod gate;
use gate::Reason;
use std::{
    cell::Cell,
    rc::Rc,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
};
#[derive(Clone)]
pub(crate) struct Controls {
    tx: async_channel::Sender<()>,
    manual: Rc<Cell<bool>>,
    generation: Arc<AtomicU64>,
    disabled: Rc<Cell<u8>>,
}
impl Controls {
    pub fn changed(&self) {
        let _ = self.tx.try_send(());
    }
    pub fn invalidate(&self) {
        self.generation.fetch_add(1, Ordering::SeqCst);
        self.changed();
    }
    pub fn accounting_changed(&self, flag: u8, enabled: bool) {
        if !enabled {
            self.disabled.set(self.disabled.get() | flag);
        }
        self.invalidate();
    }
    fn change_pause(&self) {
        self.manual.set(false);
        self.invalidate();
    }
    fn wake_reason(&self) -> Reason {
        if self.manual.replace(false) {
            Reason::Manual
        } else {
            Reason::Controls
        }
    }
}
pub(crate) const TCP: u8 = 1;
pub(crate) const DRM: u8 = 2;
pub(crate) const INDEX: u8 = 4;
pub(crate) struct Feed {
    pub controls: Controls,
    requests: async_channel::Receiver<()>,
}
impl Feed {
    pub fn new(refresh: &gtk::Button) -> Self {
        let (tx, requests) = async_channel::bounded(1);
        let controls = Controls {
            tx,
            manual: Default::default(),
            generation: Default::default(),
            disabled: Default::default(),
        };
        let send = controls.clone();
        refresh.connect_clicked(move |_| {
            send.manual.set(true);
            send.changed();
        });
        Self { controls, requests }
    }
}
pub(super) fn start(
    window: &gtk::ApplicationWindow,
    table: Table,
    work: Workspace,
    status: gtk::Label,
    speed: gtk::DropDown,
    pause: gtk::ToggleButton,
    feed: Feed,
) {
    let Feed { controls, requests } = feed;
    let w = controls.clone();
    let pause_status = status.downgrade();
    let charts = work.charts.clone();
    pause.connect_toggled(move |b| {
        charts.break_history();
        w.change_pause();
        if b.is_active()
            && let Some(status) = pause_status.upgrade()
        {
            status.set_text(t("Пауза", "Paused"));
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
    });
    let wake = controls.clone();
    let auto = Cell::new(interval(speed.selected()).is_some());
    speed.connect_selected_notify(move |s| {
        if auto.replace(interval(s.selected()).is_some()) != interval(s.selected()).is_some() {
            wake.invalidate();
        } else {
            wake.changed();
        }
    });
    let close = controls.tx.clone();
    window.connect_destroy(move |_| {
        close.close();
    });
    let owner = window.downgrade();
    glib::spawn_future_local(async move {
        let mut sampler = metrics::Sampler::default();
        let mut recorder = Recorder::default();
        let mut last_desktop_gen: Option<Option<std::path::PathBuf>> = None;
        let mut reason = Reason::Initial;
        let mut previous_generation = 0;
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
            let index_enabled = table.search_index_enabled();
            let paint_interval = [250, 500, 1000, 2000]
                .get(work.repaint.selected() as usize)
                .copied()
                .unwrap_or(500);
            let paint = !matches!(reason, Reason::Timer)
                || last_paint.is_none_or(|t| {
                    t.elapsed() >= std::time::Duration::from_millis(paint_interval)
                });
            let epoch = work.epoch.get();
            let days = if work.days.selected() == 0 { 1 } else { 7 };

            let token = controls.generation.load(Ordering::SeqCst);
            let stopped = pause.is_active();
            let automatic = interval(speed.selected()).is_some();
            let continuous = !stopped && automatic;
            let reset = previous_generation != token;
            let disabled = controls.disabled.replace(0);
            let attempt = reason.samples(stopped, automatic, minimized);
            previous_generation = token;
            if reset || (attempt && !continuous) {
                work.charts.break_history();
            }
            let generation = controls.generation.clone();
            let previous_desktop_gen = last_desktop_gen.clone();
            let result = gio::spawn_blocking(move || {
                // Apply every explicit disable, including off/on collapsed into one wake.
                if disabled & TCP != 0 {
                    sampler.set_tcp_accounting(false);
                }
                if disabled & DRM != 0 {
                    sampler.set_drm_accounting(false);
                }
                if disabled & INDEX != 0 {
                    sampler.set_search_index(false);
                }
                sampler.set_tcp_accounting(tcp);
                sampler.set_drm_accounting(drm);
                sampler.set_search_index(index_enabled);
                if reset || (attempt && !continuous) {
                    sampler.reset_rates();
                }
                let reading = if attempt && generation.load(Ordering::SeqCst) == token {
                    let load = sampler.sample().map(|(load, _previous)| load);
                    if load.is_err() || !continuous || generation.load(Ordering::SeqCst) != token {
                        sampler.reset_rates();
                    }
                    Some(load)
                } else {
                    None
                };
                let pending = sampler.discard_obsolete();
                let rows = reading
                    .as_ref()
                    .is_some_and(|r| r.is_ok() && paint)
                    .then(|| Arc::<[crate::processes::Process]>::from(sampler.rows.as_slice()));
                let icons = rows.as_ref().and_then(|_| {
                    let current = std::fs::canonicalize("/run/current-system").ok();
                    (previous_desktop_gen.as_ref() != Some(&current))
                        .then(|| (current, table::icons()))
                });
                (sampler, reading, pending, rows, icons)
            })
            .await;
            if owner.upgrade().is_none() {
                break;
            }
            let Ok((next, reading, pending, rows, icons)) = result else {
                status.set_text(t("Сбор данных прерван", "Sampling interrupted"));
                break;
            };
            sampler = next;
            // Commit history only after the owner accepts a completed observation.
            // A later Pause can invalidate the display, not an already accepted earlier reading.
            let accepted = gate::accepted(
                token,
                controls.generation.load(Ordering::SeqCst),
                epoch,
                work.epoch.get(),
            );
            let reading = reading.filter(|_| accepted);
            if accepted && let Some((_, ref index)) = icons {
                recorder.icons = index.clone();
            }
            let successful = reading.as_ref().and_then(|r| r.as_ref().ok());
            let observed = successful
                .and_then(|l| l.telemetry.collected_at)
                .filter(|_| hist && continuous);
            let failed = attempt && successful.is_none();
            if failed {
                work.charts.break_history();
            }
            if reason != Reason::Drain || reset || failed {
                let task = gio::spawn_blocking(move || {
                    if reset || failed || !continuous {
                        recorder.break_history();
                    }
                    let r = if let Some(at) = observed {
                        recorder.observe_at(epoch, &sampler.rows, at)
                    } else {
                        recorder.maintain(hist && continuous && !failed, epoch)
                    };
                    let summary = (history_page && paint).then(|| recorder.summary(days, ""));
                    (sampler, recorder, r, summary)
                })
                .await;
                let Ok((next, rec, history_status, summary)) = task else {
                    break;
                };
                sampler = next;
                recorder = rec;
                if owner.upgrade().is_none() {
                    break;
                }
                if !gate::accepted(
                    token,
                    controls.generation.load(Ordering::SeqCst),
                    epoch,
                    work.epoch.get(),
                ) {
                    // The queued controls wake applies the newer generation before sampling again.
                } else if let Some(load) = reading {
                    if let Ok(load) = load {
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
                            table.set_search_snapshot(sampler.search_index.clone());
                            table.update_headers(&load);
                            if let Some(rows) = rows {
                                let icons = icons.map(|(current, icons)| {
                                    last_desktop_gen = Some(current);
                                    icons
                                });
                                table.update_rows(rows, icons);
                            }
                            work.update(&load.telemetry, &sampler.rows, summary.as_ref());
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
                } else {
                    if let Err(e) = history_status {
                        status.set_text(&format!(
                            "{}: {e}",
                            t("История не сохранена", "History was not saved")
                        ));
                    }
                    work.update_history(summary.as_ref());
                }
            }
            if pause.is_active() || interval(speed.selected()).is_none() {
                if pending {
                    reason = match futures_lite::future::or(
                        async { Some(requests.recv().await.is_ok()) },
                        async {
                            glib::timeout_future(std::time::Duration::from_millis(100)).await;
                            None
                        },
                    )
                    .await
                    {
                        Some(false) => break,
                        Some(true) => controls.wake_reason(),
                        None => Reason::Drain,
                    };
                } else {
                    if requests.recv().await.is_err() {
                        break;
                    }
                    reason = controls.wake_reason();
                }
            } else {
                let delay = if minimized {
                    5000
                } else {
                    interval(speed.selected()).unwrap_or(1000)
                };
                let received = futures_lite::future::or(
                    async { Some(requests.recv().await.is_ok()) },
                    async {
                        glib::timeout_future(std::time::Duration::from_millis(delay)).await;
                        None
                    },
                )
                .await;
                reason = match received {
                    Some(false) => break,
                    Some(true) => controls.wake_reason(),
                    None => Reason::Timer,
                };
            }
        }
    });
}

#[cfg(test)]
#[path = "sampling/gtk_tests.rs"]
mod gtk_tests;
