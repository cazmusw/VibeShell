/// A menu is a snapshot: never close windows created after it opened. A
/// disappearing member must not prevent the remaining members from closing.
pub fn surviving_targets(
    shown: &[(u64, u32)],
    current: impl IntoIterator<Item = (u64, u32)>,
) -> Vec<(u64, u32)> {
    let mut live: std::collections::HashSet<_> = current.into_iter().collect();
    shown
        .iter()
        .copied()
        .filter(|key| live.remove(key))
        .collect()
}

pub fn unique_identifier<'a>(
    target: (&str, &str),
    managed: impl IntoIterator<Item = (&'a str, &'a str)>,
    images: impl IntoIterator<Item = ((&'a str, &'a str), &'a str)>,
) -> Option<&'a str> {
    if target.0.is_empty()
        || target.1.is_empty()
        || managed
            .into_iter()
            .filter(|&key| key == target)
            .take(2)
            .count()
            != 1
    {
        return None;
    }
    let mut matches = images.into_iter().filter(|(key, _)| *key == target);
    let (_, identifier) = matches.next()?;
    (matches.next().is_none() && !identifier.is_empty()).then_some(identifier)
}
