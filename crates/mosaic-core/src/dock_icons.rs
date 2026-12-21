//! Bounded, content-addressed images selected by the user for the Dock.

pub fn valid_key(key: &str) -> bool {
    if key.len() > 256
        || key
            .chars()
            .any(|ch| ch.is_control() || matches!(ch, '/' | '\\'))
    {
        return false;
    }
    if let Some(app) = key.strip_prefix("window:") {
        !app.is_empty() && !app.contains(':')
    } else {
        key.strip_suffix(".desktop")
            .is_some_and(|name| !name.is_empty() && !name.contains(':'))
    }
}

pub fn valid_asset(asset: &str) -> bool {
    asset.strip_suffix(".png").is_some_and(|hash| {
        hash.len() == 64
            && hash
                .bytes()
                .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
    })
}
