pub const KEYS: [&str; 24] = [
    "name",
    "pid",
    "ppid",
    "category",
    "state",
    "cpu",
    "rss",
    "vm",
    "read",
    "write",
    "threads",
    "user",
    "gpu",
    "vram",
    "nice",
    "fds",
    "elapsed",
    "tcp-rx",
    "tcp-tx",
    "power",
    "disk",
    "network",
    "description",
    "cpu-core",
];
#[derive(Debug, PartialEq, Eq)]
pub struct Item {
    pub id: String,
    pub enabled: bool,
    pub width: i32,
}
pub fn parse(value: &str) -> Vec<Item> {
    let mut out = Vec::new();
    let mut seen = std::collections::BTreeSet::new();
    for line in value.lines().take(80) {
        let a: Vec<_> = line.split('\t').collect();
        if a.len() != 3 || !KEYS.contains(&a[0]) {
            continue;
        }
        let Ok(width) = a[2].parse::<i32>() else {
            continue;
        };
        if (width != -1 && !(52..=640).contains(&width))
            || !matches!(a[1], "0" | "1")
            || !seen.insert(a[0])
        {
            continue;
        }
        out.push(Item {
            id: a[0].to_owned(),
            enabled: a[0] == "name" || a[1] == "1",
            width,
        });
    }
    out
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn restore_only_known_columns_once_and_protect_names() {
        let out = parse(
            "cpu\t1\t137\nname\t0\t-1\ncpu\t0\t55\nunknown\t1\t120\npid\t1\t999999\nram\t0\t5\n",
        );
        assert_eq!(
            out,
            vec![
                Item {
                    id: "cpu".into(),
                    enabled: true,
                    width: 137
                },
                Item {
                    id: "name".into(),
                    enabled: true,
                    width: -1
                }
            ]
        );
    }
}

pub fn sort(value: &str) -> Option<(&'static str, bool)> {
    value.lines().take(80).find_map(|line| {
        let mut v = line.split('\t');
        if v.next()? != "sort" {
            return None;
        }
        let key = v.next()?;
        let desc = match v.next()? {
            "asc" => false,
            "desc" => true,
            _ => return None,
        };
        if v.next().is_some() {
            return None;
        }
        Some((*KEYS.iter().find(|k| **k == key)?, desc))
    })
}
#[cfg(test)]
mod sort_tests {
    use super::sort;
    #[test]
    fn stable_keys_only_and_exact_direction() {
        assert_eq!(sort("sort\trss\tdesc"), Some(("rss", true)));
        assert_eq!(sort("sort\tнаш\tasc"), None);
        assert_eq!(sort("sort\tpid\tasc\textra"), None);
    }
}

/// Keep the migration source immutable. Both pages inherit the exact legacy view on
/// upgrade; after that a single atomic record contains two independent snapshots.
#[derive(Clone, Debug)]
pub struct Profiles {
    pub pages: [String; 2],
}
pub fn defaults(details: bool) -> String {
    let visible: &[&str] = if details {
        &["name", "pid", "state", "user", "cpu", "rss", "description"]
    } else {
        &["name", "state", "cpu", "rss", "disk", "network"]
    };
    let mut out = String::new();
    for key in visible
        .iter()
        .chain(KEYS.iter().filter(|k| !visible.contains(k)))
    {
        out.push_str(&format!("{key}\t{}\t-1\n", u8::from(visible.contains(key))));
    }
    out.push_str(if details {
        "sort\tpid\tasc\n"
    } else {
        "sort\tcpu\tdesc\n"
    });
    out
}
pub fn filters(s: &str) -> (bool, u32) {
    s.lines()
        .take(80)
        .find_map(|line| {
            let mut v = line.split('\t');
            if v.next()? != "filters" {
                return None;
            }
            let mine = match v.next()? {
                "1" => true,
                "0" => false,
                _ => return None,
            };
            let filter = v.next()?.parse::<u32>().ok()?;
            (v.next().is_none() && filter <= 9).then_some((mine, filter))
        })
        .unwrap_or_default()
}
impl Profiles {
    pub fn load(current: &str, legacy: &str) -> Self {
        let mut pages = if parse(legacy).is_empty() {
            [defaults(false), defaults(true)]
        } else {
            [legacy.to_owned(), legacy.to_owned()]
        };
        if let Some((a, b)) = current
            .strip_prefix("[processes]\n")
            .and_then(|v| v.split_once("[details]\n"))
        {
            for (slot, text) in pages.iter_mut().zip([a, b]) {
                if !parse(text).is_empty() {
                    *slot = text.to_owned();
                }
            }
        }
        Self { pages }
    }
    pub fn encode(&self) -> String {
        format!(
            "[processes]\n{}\n[details]\n{}\n",
            self.pages[0].trim_end(),
            self.pages[1].trim_end()
        )
    }
}
#[cfg(test)]
mod profile_tests {
    use super::*;
    #[test]
    fn old_saved_view_is_preserved_and_two_pages_never_share_edits() {
        let legacy = "pid\t1\t139\nname\t1\t203\nsort\tpid\tdesc\n";
        let mut both = Profiles::load("", legacy);
        assert!(both.pages.iter().all(|s| s == legacy));
        both.pages[1] = "rss\t1\t190\nsort\trss\tasc\nfilters\t1\t4\n".into();
        let reread = Profiles::load(&both.encode(), legacy);
        assert_eq!(reread.pages[0], legacy);
        assert_eq!(reread.pages[1], both.pages[1]);
        assert_eq!(filters(&reread.pages[1]), (true, 4));
        assert_eq!(filters(&reread.pages[0]), (false, 0));
    }
    #[test]
    fn clean_windows_views_have_different_columns_and_sort() {
        let p = Profiles::load("", "");
        let enabled = |s: &str| {
            parse(s)
                .into_iter()
                .filter(|v| v.enabled)
                .map(|v| v.id)
                .collect::<Vec<_>>()
        };
        assert_eq!(
            enabled(&p.pages[0]),
            ["name", "state", "cpu", "rss", "disk", "network"]
        );
        assert_eq!(
            enabled(&p.pages[1]),
            ["name", "pid", "state", "user", "cpu", "rss", "description"]
        );
        assert_eq!(sort(&p.pages[0]), Some(("cpu", true)));
        assert_eq!(sort(&p.pages[1]), Some(("pid", false)));
        assert_eq!(filters("filters\t1\t4294967295\n"), (false, 0));
    }
}

/// No process names, command lines or paths are written. A PID plus birth tick is
/// comparable only inside the same kernel boot and PID namespace.
pub(super) fn decode_expanded(context: Option<&str>, text: &str) -> Vec<(i32, u64)> {
    let Some(ctx) = context.filter(|s| !s.is_empty()) else {
        return Vec::new();
    };
    text.lines()
        .take(80)
        .find_map(|line| {
            let mut fields = line.split('\t');
            if fields.next()? != "expanded" || fields.next()? != ctx {
                return None;
            }
            let ids = fields.next()?;
            if fields.next().is_some() {
                return None;
            }
            Some(
                ids.split(',')
                    .take(64)
                    .filter_map(|s| {
                        let (pid, tick) = s.split_once(':')?;
                        let pid = pid.parse::<i32>().ok()?;
                        (pid > 0).then_some((pid, tick.parse::<u64>().ok()?))
                    })
                    .collect(),
            )
        })
        .unwrap_or_default()
}
#[cfg(test)]
mod expansion_tests {
    use super::*;
    #[test]
    fn expansion_never_restores_a_pid_in_another_boot_or_pid_namespace() {
        let local = "27184aa1-5656-49f7-bb76-123456789abc:129";
        let other = "27184aa1-5656-49f7-bb76-123456789abc:130";
        let text = format!("expanded\t{local}\t42:123,7:21,42:999,-1:2,8:oops\n");
        assert_eq!(
            decode_expanded(Some(local), &text),
            vec![(42, 123), (7, 21), (42, 999)]
        );
        assert!(decode_expanded(Some(other), &text).is_empty());
        assert!(decode_expanded(None, &text).is_empty());
        assert!(decode_expanded(Some(""), &text).is_empty());
    }
}
