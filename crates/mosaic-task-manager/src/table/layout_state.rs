pub const KEYS: [&str; 20] = [
    "name", "pid", "ppid", "category", "state", "cpu", "rss", "vm", "read", "write", "threads",
    "user", "gpu", "vram", "nice", "fds", "elapsed", "tcp-rx", "tcp-tx", "power",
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
