use mosaic_shell_tools::share_sources::{Capture, parse_sources};

#[test]
fn displays_portal_sources_and_preserves_the_exact_response() {
    let offered = "Monitor: HDMI-A-1 Acer Panel  \nWindow: Notes (draft) (opaque/29)\nWindow: Notes (draft) (opaque/30)\n";
    let sources = parse_sources(offered);
    assert_eq!(sources.len(), 3);
    assert_eq!(sources[0].capture, Capture::Monitor("HDMI-A-1".into()));
    assert_eq!(sources[0].detail, "Acer Panel");
    assert_eq!(sources[0].response, "Monitor: HDMI-A-1 Acer Panel  ");
    assert_eq!(sources[1].title, "Notes (draft)");
    assert_eq!(sources[1].capture, Capture::Window("opaque/29".into()));
    assert_eq!(sources[2].capture, Capture::Window("opaque/30".into()));
}

#[test]
fn skips_invalid_and_duplicate_capture_identities() {
    let sources = parse_sources(
        "Monitor: A\nMonitor: A again\nMonitor: \nWindow: title (id)\nWindow: new title (id)\nWindow: bad ()\nWindow: bad (with spaces)\nUnknown: Test\n",
    );
    assert_eq!(sources.len(), 2);
    assert_eq!(sources[0].response, "Monitor: A");
    assert_eq!(sources[1].response, "Window: title (id)");
}
