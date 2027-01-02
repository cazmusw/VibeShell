use super::*;
use serde_json::{json, Map};
fn release(v: &Value) -> Option<(&Value, &'static [&'static str])> {
    match v["type"].as_str()? {
        "fetchzip" | "tarball" => Some((v, &["expectedVersion", "archiveHash"])),
        "appimageOverride" | "archive" | "github" | "sourceOverride" | "binaryRecipe" => Some((
            v.get("release")?,
            &["version", "buildNumber", "url", "hash", "src"],
        )),
        "appimage" => Some((
            v,
            &["version", "sha256", "category", "title", "urlTemplate"],
        )),
        "editor" => Some((
            v,
            &[
                "version",
                "sha256",
                "category",
                "title",
                "buildNumber",
                "mimeTypes",
                "urlTemplate",
            ],
        )),
        "runtime" => Some((v, &["version", "sha256"])),
        "shell" => Some((v, &["package"])),
        _ => None,
    }
}
fn release_changes(raw: &[(String, String)], base: &Value) -> Result<Value, String> {
    let mut result = Map::new();
    for (f, s) in raw {
        let v = if f == "mimeTypes" {
            json!(s
                .split(',')
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .collect::<Vec<_>>())
        } else {
            Value::String(s.trim().to_owned())
        };
        if let Some(k) = f.strip_prefix("src.") {
            if !matches!(k, "url" | "hash") {
                return Err("Unsupported nested field".into());
            }
            let src = result.entry("src").or_insert_with(|| json!({}));
            src[k] = v;
        } else {
            result.insert(f.clone(), v);
        }
    }
    let different = result.iter().any(|(k, v)| {
        if k == "src" {
            v.as_object()
                .into_iter()
                .flatten()
                .any(|(f, value)| base[k].get(f) != Some(value))
        } else {
            base.get(k) != Some(v)
        }
    });
    if !different {
        return Err(t("Нет изменений.", "No changes.").into());
    }
    Ok(Value::Object(result))
}
impl Window {
    pub(super) fn data_forms(self: &Rc<Self>, b: &gtk::Box, key: &str, v: &Value) {
        if let Some((before, keys)) = release(v) {
            let mut edits = vec![];
            let exp = gtk::Expander::new(Some(t("Параметры источника", "Source fields")));
            let form = gtk::Box::new(gtk::Orientation::Vertical, 8);
            exp.set_child(Some(&form));
            form.append(&text(t(
                "Хеш проверяется при сборке. Команды и рецепты здесь не редактируются.",
                "The hash is checked during a build. Commands and recipes cannot be edited here.",
            )));
            for &f in keys {
                let Some(raw) = before.get(f) else { continue };
                let vals = if f == "src" {
                    ["url", "hash"]
                        .iter()
                        .filter_map(|&sub| {
                            Some((format!("src.{sub}"), raw.get(sub)?.as_str()?.to_owned()))
                        })
                        .collect::<Vec<_>>()
                } else if f == "mimeTypes" {
                    raw.as_array()
                        .and_then(|a| a.iter().map(Value::as_str).collect::<Option<Vec<_>>>())
                        .map(|a| vec![(f.to_owned(), a.join(", "))])
                        .unwrap_or_default()
                } else {
                    raw.as_str()
                        .map(|s| vec![(f.to_owned(), s.to_owned())])
                        .unwrap_or_default()
                };
                for (field, s) in vals {
                    if s.contains('\0') {
                        continue;
                    }
                    let e = gtk::Entry::new();
                    e.set_text(&s);
                    let l = text(&field);
                    l.set_mnemonic_widget(Some(&e));
                    form.append(&l);
                    e.update_property(&[gtk::accessible::Property::Label(&field)]);
                    form.append(&e);
                    edits.push((field, e));
                }
            }
            if !edits.is_empty() {
                let k = key.to_owned();
                let base = before.clone();
                self.button(
                    &form,
                    t(
                        "Проверить и добавить изменения источника в очередь",
                        "Review and queue source edits",
                    ),
                    move |w| {
                        let raw = edits
                            .iter()
                            .map(|(f, e)| (f.clone(), e.text().to_string()))
                            .collect::<Vec<_>>();
                        match release_changes(&raw, &base) {
                            Ok(values) => w.mutate(Edit::SetRelease {
                                key: k.clone(),
                                values,
                            }),
                            Err(e) => w.say(&e),
                        }
                    },
                );
                b.append(&exp);
            }
        }
        if let Some(settings) = v.get("settings").filter(|v| v.is_object()) {
            let exp = gtk::Expander::new(Some(t(
                "Настройки приложения (JSON)",
                "Application settings (JSON)",
            )));
            let form = gtk::Box::new(gtk::Orientation::Vertical, 6);
            exp.set_child(Some(&form));
            form.append(&text(t(
                "Настройки попадут в Nix store. Не вводите секреты.",
                "Settings enter the Nix store. Do not enter secrets.",
            )));
            let view = gtk::TextView::new();
            view.set_monospace(true);
            view.set_wrap_mode(gtk::WrapMode::WordChar);
            view.update_property(&[gtk::accessible::Property::Label(t(
                "Настройки приложения (JSON)",
                "Application settings (JSON)",
            ))]);
            let buf = view.buffer();
            buf.set_text(&format!("{settings:#}"));
            form.append(&view);
            let k = key.to_owned();
            self.button(
                &form,
                t(
                    "Проверить настройки и добавить в очередь",
                    "Validate and queue settings",
                ),
                move |w| {
                    let raw = buf.text(&buf.start_iter(), &buf.end_iter(), false);
                    if raw.len() > 512 * 1024 {
                        w.say(t("Настройки слишком велики.", "Settings are too large."));
                        return;
                    }
                    // Use the same bounded strict JSON-object decoder as project receipts:
                    // duplicate keys, reserved-number ambiguity and unbounded numbers must not slip through serde's permissive defaults.
                    match mosaic_updater_core::project::receipt_object(raw.as_bytes()) {
                        Ok(settings) => w.mutate(Edit::SetSettings {
                            key: k.clone(),
                            settings,
                        }),
                        Err(e) => w.say(&e),
                    }
                },
            );
            b.append(&exp);
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn release_pair_preserves_unknown_source_members_in_original() {
        let base = json!({"version":"1","src":{"url":"https://old","hash":"before","future":123}});
        let values = release_changes(
            &[
                ("version".into(), "2".into()),
                ("src.url".into(), "https://new".into()),
                ("src.hash".into(), "after".into()),
            ],
            &base,
        )
        .unwrap();
        assert_eq!(
            values,
            json!({"version":"2","src":{"url":"https://new","hash":"after"}})
        );
        assert!(release_changes(&[("version".into(), "1".into())], &base).is_err());
    }
}
