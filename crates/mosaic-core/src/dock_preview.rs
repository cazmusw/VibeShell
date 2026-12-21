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
