use super::*;

pub(super) struct LiveSources {
    pub(super) screens: HashMap<String, Option<(i32, i32)>>,
    pub(super) windows: HashMap<String, String>,
}

impl LiveSources {
    pub(super) fn new(tracker: &Tracker) -> Self {
        Self {
            screens: tracker
                .share_outputs()
                .map(|(name, mode)| (name.to_owned(), mode))
                .collect(),
            windows: tracker
                .share_windows()
                .map(|(id, _, app)| (id.to_owned(), app.to_owned()))
                .collect(),
        }
    }

    pub(super) fn contains(&self, capture: &Capture) -> bool {
        match capture {
            Capture::Monitor(name) => self.screens.contains_key(name),
            Capture::Window(id) => self.windows.contains_key(id),
        }
    }
}

pub(super) fn standalone_sources(tracker: &Tracker) -> Vec<Source> {
    let display = gdk::Display::default().unwrap();
    let monitors: HashMap<_, _> = display
        .monitors()
        .iter::<gdk::Monitor>()
        .filter_map(Result::ok)
        .filter_map(|monitor| Some((monitor.connector()?.to_string(), monitor.description()?)))
        .collect();
    let screens = tracker.share_outputs().map(|(name, _)| Source {
        capture: Capture::Monitor(name.into()),
        title: name.into(),
        detail: monitors
            .get(name)
            .map(ToString::to_string)
            .unwrap_or_default(),
        response: format!("Monitor: {name}"),
    });
    let windows = tracker.share_windows().map(|(id, title, app)| Source {
        capture: Capture::Window(id.into()),
        title: title.into(),
        detail: app.into(),
        response: format!("Window: {id}"),
    });
    screens.chain(windows).take(128).collect()
}
