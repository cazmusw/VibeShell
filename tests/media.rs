#![cfg(feature = "desktop")]

use gtk::glib::{Variant, variant::ToVariant};
use mosaic_shell_tools::media::{Action, Player};
use std::collections::HashMap;

fn properties(playing: bool, can_control: bool) -> HashMap<String, Variant> {
    let metadata = HashMap::from([
        ("xesam:title".to_owned(), "A\u{202e} track".to_variant()),
        ("xesam:artist".to_owned(), ["One", "Two"].to_variant()),
    ]);
    HashMap::from([
        ("Metadata".to_owned(), metadata.to_variant()),
        (
            "PlaybackStatus".to_owned(),
            if playing { "Playing" } else { "Paused" }.to_variant(),
        ),
        ("CanControl".to_owned(), can_control.to_variant()),
        ("CanPlay".to_owned(), true.to_variant()),
        ("CanPause".to_owned(), false.to_variant()),
        ("CanGoNext".to_owned(), true.to_variant()),
    ])
}

#[test]
fn playback_requires_the_right_mpris_capability_and_sanitizes_text() {
    let decode = |playing, can_control| {
        Player::from_properties(
            "org.mpris.MediaPlayer2.test".into(),
            ":1.7".into(),
            "Test",
            &properties(playing, can_control),
        )
    };
    let paused = decode(false, true);
    assert_eq!(paused.title, "A track");
    assert_eq!(paused.artist, "One, Two");
    assert!(paused.allows(Action::Play));
    assert!(!paused.allows(Action::Pause));
    assert!(paused.allows(Action::Next));
    assert!(!paused.allows(Action::Previous));
    assert!(!decode(true, true).allows(Action::Pause));
    assert!(!decode(false, false).allows(Action::Play));
}
