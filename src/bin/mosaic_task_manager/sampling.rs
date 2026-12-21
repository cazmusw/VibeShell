use crate::{dashboard::Dashboard, metrics, table::Table};
use gtk::{gio, glib, prelude::*};

#[allow(clippy::too_many_arguments)]
pub(super) fn start(
    window: &gtk::ApplicationWindow,
    table: Table,
    dashboard: Dashboard,
    count: gtk::Label,
    update_count: impl Fn(&gtk::FilterListModel) + 'static,
    speed: gtk::DropDown,
    pause: gtk::ToggleButton,
    refresh: gtk::Button,
) {
    let (wake, requests) = async_channel::bounded(1);
    refresh.connect_clicked({
        let wake = wake.clone();
        move |_| {
            let _ = wake.try_send(());
        }
    });
    pause.connect_toggled({
        let wake = wake.clone();
        move |button| {
            let paused = button.is_active();
            button.set_icon_name(if paused {
                "media-playback-start-symbolic"
            } else {
                "media-playback-pause-symbolic"
            });
            button.set_tooltip_text(Some(if paused {
                "Продолжить обновление"
            } else {
                "Приостановить обновление"
            }));
            if !paused {
                let _ = wake.try_send(());
            }
        }
    });
    speed.connect_selected_notify({
        let wake = wake.clone();
        let pause = pause.clone();
        move |_| {
            if !pause.is_active() {
                let _ = wake.try_send(());
            }
        }
    });
    window.connect_destroy(move |_| {
        wake.close();
    });
    let owner = window.downgrade();
    glib::spawn_future_local(async move {
        let mut sampler = metrics::Sampler::default();
        let mut first = true;
        let mut requested = true;
        while owner.upgrade().is_some() {
            if !requested
                && owner
                    .upgrade()
                    .and_then(|w| w.surface())
                    .and_downcast::<gtk::gdk::Toplevel>()
                    .is_some_and(|s| s.state().contains(gtk::gdk::ToplevelState::MINIMIZED))
            {
                requested =
                    futures_lite::future::or(async { requests.recv().await.is_ok() }, async {
                        glib::timeout_future_seconds(2).await;
                        false
                    })
                    .await;
                continue;
            }
            let result = gio::spawn_blocking(move || {
                let result = sampler.sample();
                (sampler, result)
            })
            .await;
            if owner.upgrade().is_none() {
                break;
            }
            let Ok((next, result)) = result else {
                count.set_text("Сбор данных прерван");
                break;
            };
            sampler = next;
            if let Ok((load, previous)) = result {
                dashboard.update(
                    load,
                    sampler.rows.iter().map(|p| u64::from(p.threads)).sum(),
                );
                table.update(&previous, &sampler.rows);
                update_count(&table.filtered);
            } else {
                count.set_text("Не удалось обновить процессы");
            }
            let delay = if first {
                450
            } else {
                [1000, 2000, 5000, 10000][speed.selected() as usize]
            };
            first = false;
            requested = futures_lite::future::or(async { requests.recv().await.is_ok() }, async {
                glib::timeout_future(std::time::Duration::from_millis(delay)).await;
                false
            })
            .await;
            if !requested && pause.is_active() {
                if requests.recv().await.is_err() {
                    break;
                }
                requested = true;
            }
        }
    });
}
