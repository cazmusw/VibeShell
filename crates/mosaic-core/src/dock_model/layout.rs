pub fn divider_index(pinned: impl IntoIterator<Item = bool>) -> Option<usize> {
    pinned
        .into_iter()
        .position(|pinned| !pinned)
        .filter(|index| *index != 0)
}

pub fn fitting_icon_size(requested: u32, count: usize, width: u32) -> u32 {
    let requested = requested.clamp(32, 80);
    if count == 0 {
        return requested;
    }
    (32..=requested)
        .rev()
        .find(|size| {
            let slot = u64::from(size + 14_u32.max(size / 4 + 2));
            (count as u64).saturating_mul(slot).saturating_add(140) <= u64::from(width)
        })
        .unwrap_or(32)
}

pub fn visual_icon_size(slot: u32, percent: u32) -> u32 {
    (slot * percent + 50) / 100
}

pub fn pin_before_at<'a>(
    slots: impl IntoIterator<Item = (&'a str, f64)>,
    position: f64,
) -> &'a str {
    slots
        .into_iter()
        .find(|(_, midpoint)| position <= *midpoint)
        .map_or("", |(id, _)| id)
}

pub fn reorder(pins: &[String], source: &str, before: &str) -> Result<Vec<String>, String> {
    let mut result = crate::desktop::dock_order(pins, &[]);
    if !result.iter().any(|p| p == source)
        || !before.is_empty() && !result.iter().any(|p| p == before)
    {
        return Err("Закрепление не найдено".into());
    }
    if source == before {
        return Ok(result);
    }
    result.retain(|p| p != source);
    let at = result
        .iter()
        .position(|p| p == before)
        .unwrap_or(result.len());
    result.insert(at, source.to_owned());
    Ok(result)
}
