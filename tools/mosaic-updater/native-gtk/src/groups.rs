//! Groups and roles use a narrow GTK snapshot; the existing model owns every edit.
use super::{accessible, english, label};
use gtk::glib;
use gtk::prelude::*;
use gtk::subclass::prelude::*;
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::sync::OnceLock;

#[derive(Default, Debug, PartialEq, Eq)]
struct Catalog<'a> {
    groups: Vec<(Option<&'a str>, Vec<&'a str>)>,
    roles: Vec<(&'a str, Vec<&'a str>)>,
}

fn optional<'a>(flag: &str, value: &'a str) -> Option<Option<&'a str>> {
    match (flag, value) {
        ("0", "") => Some(None),
        ("1", value) => Some(Some(value)),
        _ => None,
    }
}

fn aggregate<'a>(cells: &[&'a str]) -> Option<Catalog<'a>> {
    let chunks = cells.chunks_exact(5);
    if !chunks.remainder().is_empty() {
        return None;
    }
    let mut groups = BTreeMap::new();
    let mut roles = BTreeMap::new();
    for (i, row) in chunks.enumerate() {
        let group = optional(row[1], row[2])?;
        let role = optional(row[3], row[4])?;
        groups
            .entry(group)
            .or_insert_with(|| (i, Vec::new()))
            .1
            .push(row[0]);
        if let Some(role) = role {
            roles.entry(role).or_insert_with(Vec::new).push(row[0]);
        }
    }
    // As in the original UI, missing and explicit empty are distinct buckets.
    // They share a display sort key; preserve their first-seen order on ties.
    let mut groups: Vec<_> = groups.into_iter().collect();
    groups.sort_by_key(|(name, (i, _))| (name.unwrap_or(""), *i));
    Some(Catalog {
        groups: groups
            .into_iter()
            .map(|(key, (_, mut members))| {
                members.sort_unstable();
                (key, members)
            })
            .collect(),
        roles: roles
            .into_iter()
            .map(|(key, mut members)| {
                members.sort_unstable();
                (key, members)
            })
            .collect(),
    })
}

mod imp {
    use super::*;
    #[derive(Default, glib::Properties)]
    #[properties(wrapper_type = super::Groups)]
    pub struct Groups {
        #[property(get, construct_only)]
        records: RefCell<glib::StrV>,
        #[property(get, construct_only, default = "")]
        modules_text: RefCell<String>,
        #[property(get, construct_only, default = "")]
        desktop_modules_text: RefCell<String>,
    }
    #[glib::object_subclass]
    impl ObjectSubclass for Groups {
        const NAME: &'static str = "MosaicUpdaterNativeGroups";
        type Type = super::Groups;
        type ParentType = gtk::Box;
    }
    #[glib::derived_properties]
    impl ObjectImpl for Groups {
        fn signals() -> &'static [glib::subclass::Signal] {
            static SIGNALS: OnceLock<Vec<glib::subclass::Signal>> = OnceLock::new();
            SIGNALS.get_or_init(|| {
                vec![glib::subclass::Signal::builder("rename-group")
                    .param_types([String::static_type(), String::static_type()])
                    .build()]
            })
        }
        fn constructed(&self) {
            self.parent_constructed();
            let page = self.obj();
            let cells = self.records.borrow();
            let cells: Vec<_> = cells.iter().map(|s| s.as_str()).collect();
            populate(
                &page,
                &cells,
                &self.modules_text.borrow(),
                &self.desktop_modules_text.borrow(),
            );
        }
    }
    impl WidgetImpl for Groups {}
    impl BoxImpl for Groups {}
}
glib::wrapper! {
    pub struct Groups(ObjectSubclass<imp::Groups>)
        @extends gtk::Box,gtk::Widget,
        @implements gtk::Accessible,gtk::Buildable,gtk::ConstraintTarget,gtk::Orientable;
}
fn card(title: &str, members: &[&str]) -> gtk::Box {
    let row = gtk::Box::new(gtk::Orientation::Vertical, 6);
    row.add_css_class("record");
    row.append(&label(title, Some("section-title")));
    let body = members.join(", ");
    if !body.is_empty() {
        row.append(&label(&body, Some("caption")));
    }
    row
}
fn rename_form(page: &Groups, old: &str, en: bool) -> gtk::Expander {
    let exp = gtk::Expander::new(Some(if en {
        "Rename group"
    } else {
        "Переименовать группу"
    }));
    let form = gtk::Box::new(gtk::Orientation::Vertical, 8);
    let hint = if en { "New name" } else { "Новое имя" };
    form.append(&label(hint, Some("caption")));
    let entry = gtk::Entry::builder().text(old).hexpand(true).build();
    accessible(&entry, hint);
    form.append(&entry);
    let button = gtk::Button::new();
    let caption = if en {
        "Queue rename"
    } else {
        "Добавить в очередь"
    };
    button.set_child(Some(&label(caption, None)));
    accessible(&button, caption);
    let owner = page.downgrade();
    let old = old.to_owned();
    button.connect_clicked(move |_| {
        if let Some(page) = owner.upgrade() {
            page.emit_by_name::<()>("rename-group", &[&old, &entry.text().as_str()]);
        }
    });
    form.append(&button);
    exp.set_child(Some(&form));
    exp
}
fn populate(page: &Groups, cells: &[&str], modules: &str, desktop_modules: &str) {
    page.set_orientation(gtk::Orientation::Vertical);
    page.set_spacing(12);
    let en = english();
    let Some(catalog) = aggregate(cells) else {
        page.append(&label(
            if en {
                "Cannot display groups: invalid text."
            } else {
                "Не удалось отобразить группы: недопустимый текст."
            },
            None,
        ));
        return;
    };
    for (name, members) in &catalog.groups {
        let named = name.filter(|s| !s.is_empty());
        let title = named.unwrap_or(if en {
            "Ungrouped"
        } else {
            "Без группы"
        });
        let group = card(title, members);
        if let Some(key) = named {
            group.append(&rename_form(page, key, en));
        }
        page.append(&group);
    }
    for (name, members) in &catalog.roles {
        let prefix = if en { "Role: " } else { "Роль: " };
        page.append(&card(&format!("{prefix}{name}"), members));
    }
    for (title, text) in [("modules", modules), ("desktopModules", desktop_modules)] {
        if !text.is_empty() {
            let disclosure = gtk::Expander::new(Some(title));
            let value = label(text, Some("code"));
            value.set_selectable(true);
            disclosure.set_child(Some(&value));
            page.append(&disclosure);
        }
    }
    if catalog.groups.is_empty() && catalog.roles.is_empty() {
        page.append(&label(
            if en {
                "No groups or roles declared."
            } else {
                "Группы и роли не заданы."
            },
            None,
        ));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn text_construct_defaults_and_explicit_values_reach_real_setters() {
        crate::tests::assert_string_defaults::<imp::Groups>(2);
    }
    #[test]
    fn owners_sorted_by_raw_name_without_merging_missing_and_label() {
        let records = [
            "z",
            "1",
            "Tools",
            "1",
            "fonts",
            "u",
            "0",
            "",
            "0",
            "",
            "c",
            "1",
            "Ungrouped",
            "1",
            "other",
            "a",
            "1",
            "Tools",
            "1",
            "fonts",
            "x",
            "1",
            "Русский",
            "0",
            "",
        ];
        let result = aggregate(&records).unwrap();
        assert_eq!(
            result.groups,
            vec![
                (None, vec!["u"]),
                (Some("Tools"), vec!["a", "z"]),
                (Some("Ungrouped"), vec!["c"]),
                (Some("Русский"), vec!["x"])
            ]
        );
        assert_eq!(
            result.roles,
            vec![("fonts", vec!["a", "z"]), ("other", vec!["c"])]
        );
    }
    #[test]
    fn absent_and_empty_stay_distinct_even_with_equal_display_keys() {
        let records = ["a", "1", "", "1", "", "b", "0", "", "0", ""];
        assert_eq!(
            aggregate(&records).unwrap(),
            Catalog {
                groups: vec![(Some(""), vec!["a"]), (None, vec!["b"])],
                roles: vec![("", vec!["a"])]
            }
        );
    }
    #[test]
    fn malformed_projection_never_partially_renders() {
        for cells in [
            &["valid", "0", "", "0", "", "odd"][..],
            &["a", "0", "unexpected", "0", ""],
            &["a", "1", "g", "2", "r"],
        ] {
            assert!(aggregate(cells).is_none());
        }
        assert_eq!(aggregate(&[]), Some(Catalog::default()));
    }
}
