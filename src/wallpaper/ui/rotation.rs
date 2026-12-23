use super::*;
use std::time::{SystemTime, UNIX_EPOCH};

impl Wallpapers {
    pub(super) fn start_rotation(
        self: &Rc<Self>,
        name: &str,
        preference: &Preference,
        player: &Rc<Playback>,
    ) {
        if preference.playlist.entries.is_empty() || preference.playlist.validate().is_err() {
            return;
        }
        let (weak, player) = (Rc::downgrade(self), Rc::downgrade(player));
        let connector = name.to_owned();
        let (name, base) = (connector.clone(), preference.clone());
        let index = Cell::new(None);
        let busy = Rc::new(Cell::new(false));
        let step = Rc::new(move || {
            let (Some(state), Some(player)) = (weak.upgrade(), player.upgrade()) else {
                return glib::ControlFlow::Break;
            };
            if !state.can_animate(&name, &base) || busy.get() {
                return glib::ControlFlow::Continue;
            }
            let seed = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .subsec_nanos() as usize;
            let Some(chosen) = base.playlist.next(index.get(), seed) else {
                return glib::ControlFlow::Break;
            };
            if index.get() == Some(chosen) {
                return glib::ControlFlow::Continue;
            }
            index.set(Some(chosen));
            busy.set(true);
            let mut item = base.clone();
            let path = item.playlist.entries[chosen].clone();
            item.video = is_video(&path).then(|| path.clone());
            item.image = (!is_video(&path)).then_some(path);
            let (weak, player, busy, name) = (
                Rc::downgrade(&state),
                Rc::downgrade(&player),
                busy.clone(),
                name.clone(),
            );
            glib::spawn_future_local(async move {
                let decoded = prepare(item.clone()).await;
                busy.set(false);
                let (Some(state), Some(player)) = (weak.upgrade(), player.upgrade()) else {
                    return;
                };
                if let Ok(Some(media)) = decoded {
                    player.set_media(media, &state.videos, item.independent_video);
                    player.animate(state.can_animate(&name, &item));
                } else {
                    diagnostics::event("shell", "wallpaper_playlist_item_unavailable", 1);
                }
            });
            glib::ControlFlow::Continue
        });
        if selected_path(preference).is_none() {
            let _ = step();
        }
        let timer =
            glib::timeout_add_seconds_local(preference.playlist.interval_seconds, move || step());
        if let Some(output) = self.layers.borrow_mut().get_mut(connector.as_str()) {
            output.rotation = Some(timer);
        } else {
            timer.remove();
        }
    }
}
