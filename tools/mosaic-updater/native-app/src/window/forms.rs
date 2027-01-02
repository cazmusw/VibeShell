use super::*;
use serde_json::{json, Map};
const TYPES: &[&str] = &[
    "nixpkgs",
    "appimage",
    "archive",
    "github",
    "fetchzip",
    "tarball",
    "sourceOverride",
    "binaryRecipe",
];
const COMMON: &[&str] = &[
    "source",
    "group",
    "attribute",
    "expectedVersion",
    "role",
    "priority",
    "order",
    "program",
    "requires",
    "mimeTypes",
];
fn fields(kind: &str) -> impl Iterator<Item = &'static str> {
    let specific: &[&str] = match kind {
        "appimage" => &["release.version", "release.url", "release.hash"],
        "archive" => &[
            "release.version",
            "release.buildNumber",
            "release.url",
            "release.hash",
        ],
        "github" => &[
            "repo",
            "release.version",
            "release.hash",
            "patch-version",
            "patch-files",
        ],
        "fetchzip" => &["archiveHash", "urlTemplate", "changelogTemplate"],
        "tarball" => &[
            "archiveHash",
            "urlTemplate",
            "toolNameTemplate",
            "replace.from",
            "replace.to",
        ],
        "sourceOverride" => &[
            "builderSource",
            "recipe",
            "arguments",
            "release.version",
            "release.src.url",
            "release.src.hash",
        ],
        "binaryRecipe" => &[
            "builderSource",
            "recipe",
            "release.version",
            "release.url",
            "release.hash",
        ],
        _ => &[],
    };
    COMMON.iter().chain(specific).copied()
}
fn response(mut req: Value) -> Result<Value, String> {
    if req["op"] == "typed_values" {
        for field in ["order", "priority"] {
            if let Some(raw) = req["raw"][field].as_str() {
                let mut n = 0;
                let mut norm = String::with_capacity(raw.len());
                for c in raw.chars() {
                    // GLib accepts one Unicode scalar and returns -1 or a decimal digit.
                    let d = unsafe { glib::ffi::g_unichar_digit_value(c as u32) };
                    if (0..=9).contains(&d) {
                        n += 1;
                        norm.push(char::from(b'0' + d as u8));
                    } else {
                        norm.push(c)
                    }
                }
                if n > 4300 {
                    return Err(format!("{field}: integer is too long"));
                }
                req["raw"][field] = norm.into();
            }
        }
    }
    let r = mosaic_updater_core::evaluate(req)?;
    if r["ok"] == true {
        Ok(r["value"].clone())
    } else {
        Err(format!(
            "{}: {}",
            r["code"].as_str().unwrap_or("Invalid form"),
            r["field"].as_str().unwrap_or("")
        ))
    }
}
fn form_values(kind: &str, raw: Map<String, Value>, old: &Value) -> Result<Value, String> {
    let mut next = response(json!({"op":"typed_values","recipe_kind":kind,"raw":raw}))?;
    // The form shows only one patch version; never drop the rest.
    if kind == "github" {
        if let (Some(prior), Some(add)) = (
            old.get("patches").and_then(Value::as_object),
            next.get_mut("patches").and_then(Value::as_object_mut),
        ) {
            let mut merged = prior.clone();
            merged.extend(std::mem::take(add));
            *add = merged;
        }
    }
    Ok(next)
}
fn named<T: IsA<gtk::Widget>>(b: &gtk::Box, cap: &str, input: &T) {
    let label = text(cap);
    label.set_mnemonic_widget(Some(input));
    b.append(&label);
    input
        .as_ref()
        .update_property(&[gtk::accessible::Property::Label(cap)]);
    b.append(input);
}
enum Input {
    Text(gtk::Entry),
    Choice(gtk::DropDown, Vec<String>),
}
impl Input {
    fn value(&self) -> String {
        match self {
            Self::Text(e) => e.text().to_string(),
            Self::Choice(d, m) => m.get(d.selected() as usize).cloned().unwrap_or_default(),
        }
    }
}
fn choice(b: &gtk::Box, cap: &str, mut list: Vec<String>, current: &str) -> Input {
    if !list.iter().any(|s| s == current) {
        list.insert(0, current.into());
    }
    let names = list.iter().map(String::as_str).collect::<Vec<_>>();
    let d = gtk::DropDown::from_strings(&names);
    d.set_selected(list.iter().position(|s| s == current).unwrap_or(0) as u32);
    named(b, cap, &d);
    Input::Choice(d, list)
}
impl Window {
    pub(super) fn recipe_control(
        self: &Rc<Self>,
        parent: &gtk::Box,
        key: Option<String>,
        rec: Value,
    ) {
        let Some(channels) = self
            .data
            .borrow()
            .loaded
            .as_ref()
            .map(|l| l.channels.clone())
        else {
            return;
        };
        let default = self
            .data
            .borrow()
            .source
            .clone()
            .unwrap_or_else(|| "stable".into());
        let exp = gtk::Expander::new(Some(t("Редактор типа сборки", "Build-type editor")));
        parent.append(&exp);
        let b = gtk::Box::new(gtk::Orientation::Vertical, 8);
        exp.set_child(Some(&b));
        let id = gtk::Entry::new();
        if let Some(k) = &key {
            id.set_text(k);
            id.set_editable(false);
        }
        named(&b, t("Ключ записи", "Record key"), &id);
        let kind = match rec["type"].as_str() {
            Some("package") | None => "nixpkgs",
            Some("appimageOverride") => "appimage",
            Some(k) => k,
        };
        let kind = choice(
            &b,
            t("Тип сборки", "Build type"),
            TYPES.iter().map(|s| s.to_string()).collect(),
            kind,
        );
        let form = gtk::Box::new(gtk::Orientation::Vertical, 8);
        let widget = form.clone();
        let key = key.clone();
        let args = Rc::new((rec, channels, default));
        self.button(
            &b,
            t(
                "Показать поля выбранного типа",
                "Show fields for selected type",
            ),
            move |w| {
                let (rec, channels, default) = args.as_ref();
                let k = kind.value();
                clear(&widget);
                if !TYPES.contains(&k.as_str()) {
                    widget.append(&text(t(
                        "Тип доступен только для чтения.",
                        "Read-only type.",
                    )));
                    return;
                }
                widget.append(&text(t(
                    "Форма изменяет только очередь. Перед записью проверьте различия.",
                    "This form changes the queue only. Review the diff before saving.",
                )));
                let mut controls = vec![];
                for f in fields(&k) {
                    let val = match response(json!({"op":"field_value","record":rec,"path":f})) {
                        Ok(v) => v.as_str().unwrap_or("").to_string(),
                        Err(e) => {
                            widget.append(&text(&e));
                            return;
                        }
                    };
                    if val.contains('\0') {
                        widget.append(&text(t(
                            "Недопустимый текст: форма доступна только для чтения.",
                            "Unsupported text: this form is read only.",
                        )));
                        return;
                    }
                    let c = match f {
                        "source" | "builderSource" => choice(
                            &widget,
                            f,
                            channels.clone(),
                            if val.is_empty() { default } else { &val },
                        ),
                        "arguments" => {
                            choice(&widget, f, vec!["".into(), "codex = null".into()], &val)
                        }
                        "recipe" => choice(
                            &widget,
                            f,
                            vec![
                                "".into(),
                                if k == "sourceOverride" {
                                    "pkgs/by-name/ch/chatgpt/package.nix"
                                } else {
                                    "pkgs/by-name/lm/lmstudio/linux.nix"
                                }
                                .into(),
                            ],
                            &val,
                        ),
                        _ => {
                            let e = gtk::Entry::new();
                            e.set_text(&val);
                            named(&widget, f, &e);
                            Input::Text(e)
                        }
                    };
                    controls.push((f, c));
                }
                let key = key.clone();
                let id = id.clone();
                let old = rec.clone();
                w.button(
                    &widget,
                    t(
                        "Проверить и добавить форму в очередь",
                        "Validate and queue form",
                    ),
                    move |w| {
                        let raw = controls
                            .iter()
                            .map(|(f, c)| (f.to_string(), Value::String(c.value())))
                            .collect();
                        let fields = match form_values(&k, raw, &old) {
                            Ok(v) => v,
                            Err(e) => {
                                w.say(&e);
                                return;
                            }
                        };
                        let edit = match &key {
                            Some(key) => Edit::ChangeType {
                                key: key.clone(),
                                kind: k.clone(),
                                fields,
                            },
                            None => Edit::AddTyped {
                                key: id.text().trim().to_string(),
                                kind: k.clone(),
                                fields,
                            },
                        };
                        w.mutate(edit);
                    },
                );
            },
        );
        b.append(&form);
    }
    pub(super) fn package_controls(self: &Rc<Self>, b: &gtk::Box, key: &str, v: &Value) {
        let key = key.to_owned();
        let rec = v.clone();
        let exp = gtk::Expander::new(Some(t("Параметры пакета", "Package settings")));
        b.append(&exp);
        let form = gtk::Box::new(gtk::Orientation::Vertical, 6);
        exp.set_child(Some(&form));
        let advanced = self.data.borrow().advanced;
        let source = rec["source"].as_str().unwrap_or("stable").to_owned();
        let protected = rec["type"] != "package"
            || [
                "expectedVersion",
                "archiveHash",
                "attribute",
                "release",
                "recipe",
                "channelOverride",
            ]
            .iter()
            .any(|k| rec.get(k).is_some());
        let src_control = (!protected).then(|| {
            let channels = self
                .data
                .borrow()
                .loaded
                .as_ref()
                .map(|l| l.channels.clone())
                .unwrap_or_default();
            choice(
                &form,
                t("Канал пакета", "Package channel"),
                channels,
                &source,
            )
        });
        let mut edits = vec![];
        for &field in if advanced {
            &[
                "group",
                "attribute",
                "role",
                "priority",
                "order",
                "expectedVersion",
            ][..]
        } else {
            &["group"][..]
        } {
            let original = match rec.get(field) {
                Some(Value::String(s)) => s.clone(),
                Some(Value::Number(n)) => n.to_string(),
                _ => String::new(),
            };
            if original.contains('\0') {
                continue;
            }
            let e = gtk::Entry::new();
            e.set_text(&original);
            named(&form, field, &e);
            edits.push((field, e, original));
        }
        let k = key.clone();
        self.button(
            &form,
            t("Добавить правку в очередь", "Queue field changes"),
            move |w| {
                let mut delta = Map::new();
                if let Some(c) = &src_control {
                    let selected = c.value();
                    if selected != source {
                        delta.insert("source".into(), selected.into());
                    }
                }

                for (f, e, original) in &edits {
                    let s = e.text();
                    let s = s.trim();
                    if s == original {
                        continue;
                    }
                    let val = if s.is_empty() {
                        Value::Null
                    } else if matches!(*f, "order" | "priority") {
                        let data = match response(
                            json!({"op":"typed_values","recipe_kind":"nixpkgs","raw":{*f:s}}),
                        ) {
                            Ok(d) => d,
                            Err(e) => {
                                w.say(&e);
                                return;
                            }
                        };
                        data[*f].clone()
                    } else {
                        Value::String(s.into())
                    };
                    delta.insert(f.to_string(), val);
                }
                if !delta.is_empty() {
                    w.mutate(Edit::EditFields {
                        key: k.clone(),
                        fields: Value::Object(delta),
                    })
                }
            },
        );
        if advanced {
            self.recipe_control(b, Some(key), v.clone())
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn all_forms_parse_typed_values_and_keep_other_patches() {
        for &k in TYPES {
            let mut raw = Map::new();
            for f in fields(k) {
                raw.insert(f.into(), "".into());
            }
            raw.insert("priority".into(), " ২_৭ ".into());
            assert_eq!(form_values(k, raw, &json!({})).unwrap()["priority"], 27);
        }
        let raw = json!({"patch-version":"new","patch-files":"p1, p2"})
            .as_object()
            .unwrap()
            .clone();
        assert_eq!(
            form_values("github", raw, &json!({"patches":{"before":["old"]}})).unwrap()["patches"],
            json!({"before":["old"],"new":["p1","p2"]})
        );
        assert!(form_values(
            "archive",
            json!({"garbage":"x"}).as_object().unwrap().clone(),
            &Value::Null
        )
        .is_err());
    }
}
