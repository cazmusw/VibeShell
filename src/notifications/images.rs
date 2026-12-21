use super::*;

impl Notifications {
    pub(super) fn notification_image(
        &self,
        hints: &HashMap<String, glib::Variant>,
    ) -> NotificationImage {
        if let Some(texture) = pixels::inline_texture(hints) {
            return NotificationImage {
                texture: Some(texture),
                request: None,
            };
        }
        let request = pixels::file_path(hints)
            .map(Rc::new)
            .filter(|request| self.image_requests.try_send(request.clone()).is_ok());
        NotificationImage {
            texture: pixels::legacy_texture(hints),
            request,
        }
    }

    pub(super) fn load_images(self: &Rc<Self>, receiver: async_channel::Receiver<Rc<PathBuf>>) {
        let server = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            while let Ok(request) = receiver.recv().await {
                if !server
                    .upgrade()
                    .is_some_and(|server| server.state.borrow().waits_for_image(&request))
                {
                    continue;
                }
                let path = (*request).clone();
                let result = gio::spawn_blocking(move || pixels::file_preview(&path))
                    .await
                    .ok()
                    .flatten();
                let Some(server) = server.upgrade() else {
                    return;
                };
                let texture = result.map(pixels::file_texture);
                let (visible, history) = server
                    .state
                    .borrow_mut()
                    .receive_image(&request, texture.as_ref());
                if visible {
                    server.repaint();
                }
                if history {
                    server.schedule_history_refresh();
                }
            }
        });
    }
}
