//! Ordered, data-only compatibility inventory for the public --list-json CLI.
//! Nix/Gio/Flatpak reads and active-profile checks belong to the OS adapter.
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::cmp::Ordering;
use std::collections::HashMap;
use std::io::{self, Write};

const MAX_OUTPUT: usize = 32 * 1024 * 1024;
const OUTPUTS: [&str; 8] = [
    "-bin",
    "-out",
    "-dev",
    "-doc",
    "-man",
    "-lib",
    "-info",
    "-steamcompattool",
];

/// Replacing an existing entry must leave it in its original slot, as in Python.
struct Ordered<V> {
    entries: Vec<(String, V)>,
    index: HashMap<String, usize>,
}
impl<V> Ordered<V> {
    fn new() -> Self {
        Self {
            entries: Vec::new(),
            index: HashMap::new(),
        }
    }
    fn get(&self, key: &str) -> Option<&V> {
        self.index.get(key).map(|&i| &self.entries[i].1)
    }
    fn entry(&mut self, key: &str, initial: V) -> &mut V {
        let i = match self.index.get(key) {
            Some(&i) => i,
            None => {
                let i = self.entries.len();
                self.entries.push((key.to_owned(), initial));
                self.index.insert(key.to_owned(), i);
                i
            }
        };
        &mut self.entries[i].1
    }
}
impl<V: Copy> Ordered<V> {
    fn set(&mut self, key: &str, value: V) {
        *self.entry(key, value) = value;
    }
}

fn package_parts(basename: &str) -> Option<(&str, &str)> {
    let (_, store_name) = basename.split_once('-')?;
    if store_name.contains('\n') {
        return None;
    }
    for (pos, _) in store_name.match_indices('-') {
        let version = &store_name[pos + 1..];
        if pos > 0
            && (version.as_bytes().first().is_some_and(u8::is_ascii_digit)
                || version.starts_with("GE-Proton"))
        {
            let bare = OUTPUTS
                .iter()
                .find_map(|suffix| version.strip_suffix(suffix))
                .unwrap_or(version);
            return Some((&store_name[..pos], bare));
        }
    }
    None
}

#[derive(Eq, PartialEq, Ord, PartialOrd)]
enum Part<'a> {
    Text(&'a str),
    Number(usize, &'a str),
}

fn parts(mut version: &str) -> impl Iterator<Item = Part<'_>> {
    std::iter::from_fn(move || {
        version = version.trim_start_matches(|c: char| !c.is_ascii_alphanumeric());
        if version.is_empty() {
            return None;
        }
        let numeric = version.as_bytes()[0].is_ascii_digit();
        let size = version
            .bytes()
            .take_while(|b| {
                if numeric {
                    b.is_ascii_digit()
                } else {
                    b.is_ascii_alphabetic()
                }
            })
            .count();
        let (part, rest) = version.split_at(size);
        version = rest;
        Some(if numeric {
            let canonical = part.trim_start_matches('0');
            Part::Number(canonical.len(), canonical)
        } else {
            Part::Text(part)
        })
    })
}

fn versions<'a>(paths: impl Iterator<Item = &'a str>) -> Vec<(String, &'a str)> {
    let mut installed = Ordered::new();
    for path in paths {
        let Some((name, version)) = package_parts(path) else {
            continue;
        };
        let current = installed.entry(name, version);
        if *current != version
            && parts(&version.to_lowercase()).cmp(parts(&current.to_lowercase()))
                == Ordering::Greater
        {
            *current = version;
        }
    }
    installed.entries
}

#[derive(Copy, Clone, Serialize, Default)]
struct Item<'a> {
    name: &'a str,
    title: &'a str,
    installed: &'a str,
    configured: &'a str,
    latest: &'a str,
    source: &'a str,
    update: bool,
    details: &'a str,
    check_error: &'a str,
}

fn items<'a>(
    configured: Vec<[&'a str; 4]>,
    installed: Vec<[&'a str; 2]>,
    desktops: Vec<[&'a str; 5]>,
) -> Vec<(String, Item<'a>)> {
    let mut rows = Ordered::new();
    let installed_by_name: HashMap<_, _> =
        installed.iter().map(|&[name, ver]| (name, ver)).collect();
    for [name, title, configured, source] in configured {
        rows.set(
            name,
            Item {
                name,
                title,
                installed: installed_by_name.get(name).copied().unwrap_or(""),
                configured,
                source,
                ..Item::default()
            },
        );
    }
    for [name, installed] in installed {
        rows.entry(
            name,
            Item {
                name,
                title: name,
                installed,
                ..Item::default()
            },
        );
    }
    // Resolve every alias against the original collection. Adding synthetic
    // desktop keys early would allow them to capture subsequent launchers.
    let mut groups = Ordered::new();
    for [id, title, store, executable, version] in desktops {
        let name = [store, executable, id]
            .into_iter()
            .find(|k| !k.is_empty() && rows.get(k).is_some())
            .unwrap_or(id);
        let mut row = rows.get(name).copied().unwrap_or(Item {
            name,
            title,
            installed: version,
            details: "Внешний ярлык",
            ..Item::default()
        });
        row.title = title;
        if row.installed.is_empty() {
            row.installed = version;
        }
        groups.entry(name, Vec::new()).push((id, row));
    }
    for (name, entries) in groups.entries {
        if let [(_, row)] = entries.as_slice() {
            rows.set(&name, *row);
        } else {
            for (id, row) in entries {
                rows.set(&format!("desktop:{id}"), row);
            }
        }
    }
    rows.entries
}

// Duplicated desktop aliases may point at one very long configured field:
// bound serialized output before allocating a Value containing every copy.
struct Budget(usize);
impl Write for Budget {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.0 = self
            .0
            .checked_sub(bytes.len())
            .ok_or_else(|| io::Error::other("inventory result exceeds limit"))?;
        Ok(bytes.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}
fn bounded(value: &impl Serialize) -> Result<Value, String> {
    serde_json::to_writer(Budget(MAX_OUTPUT), value)
        .map_err(|_| "inventory result exceeds limit".to_owned())?;
    serde_json::to_value(value).map_err(|_| "invalid inventory result".to_owned())
}

#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
enum Request<'a> {
    LegacyVersions {
        #[serde(borrow)]
        paths: Vec<&'a str>,
    },
    LegacyItems {
        #[serde(borrow)]
        configured: Vec<[&'a str; 4]>,
        #[serde(borrow)]
        installed: Vec<[&'a str; 2]>,
        #[serde(borrow)]
        desktops: Vec<[&'a str; 5]>,
    },
}

pub fn evaluate(op: &str, req: &Value) -> Result<Value, String> {
    match (
        op,
        Request::deserialize(req).map_err(|_| "invalid legacy inventory request".to_owned())?,
    ) {
        ("legacy_versions", Request::LegacyVersions { paths }) => {
            bounded(&versions(paths.into_iter()))
        }
        (
            "legacy_items",
            Request::LegacyItems {
                configured,
                installed,
                desktops,
            },
        ) => bounded(&items(configured, installed, desktops)),
        _ => Err("invalid legacy inventory operation".to_owned()),
    }
}
