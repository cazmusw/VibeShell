mod storage;

pub use storage::create;
use storage::list;

use crate::files_locale::tr;
use gtk::{gio, glib, prelude::*};
use std::{
    cell::RefCell,
    path::{Path, PathBuf},
    rc::Rc,
};

pub struct Picker {
    choice: gtk::DropDown,
    paths: Rc<RefCell<Vec<PathBuf>>>,
}

#[derive(Clone)]
pub enum Source {
    Builtin(&'static Builtin),
    File(PathBuf),
}

pub struct Builtin {
    label: &'static str,
    extension: &'static str,
    bytes: &'static [u8],
}

const BUILTINS: [Builtin; 4] = [
    Builtin {
        label: "Текстовый файл",
        extension: "txt",
        bytes: b"",
    },
    Builtin {
        label: "Архив ZIP",
        extension: "zip",
        bytes: b"PK\x05\x06\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0",
    },
    Builtin {
        label: "Документ Word",
        extension: "doc",
        bytes: include_bytes!("../../../assets/templates/blank.doc"),
    },
    Builtin {
        label: "Презентация PowerPoint",
        extension: "pptx",
        bytes: include_bytes!("../../../assets/templates/blank.pptx"),
    },
];

impl Picker {
    pub fn add(panel: &gtk::Box, name: &gtk::Entry) -> Self {
        let directory = glib::user_special_dir(glib::UserDirectory::Templates)
            .filter(|path| path != &glib::home_dir());
        let label = gtk::Label::new(Some(tr("Шаблон")));
        label.set_xalign(0.0);
        let model = gtk::StringList::new(&[tr("Пустой файл")]);
        for builtin in &BUILTINS {
            model.append(&format!("{} (.{})", tr(builtin.label), builtin.extension));
        }
        let choice = gtk::DropDown::new(Some(model.clone()), gtk::Expression::NONE);
        label.set_mnemonic_widget(Some(&choice));
        choice.update_property(&[gtk::accessible::Property::Label(tr("Шаблон"))]);
        panel.append(&label);
        panel.append(&choice);

        let paths = Rc::new(RefCell::new(Vec::new()));
        let by_choice = paths.clone();
        let weak_name = name.downgrade();
        let previous = RefCell::new(String::new());
        choice.connect_selected_notify(move |choice| {
            let Some(name) = weak_name.upgrade() else {
                return;
            };
            let paths = by_choice.borrow();
            let suggestion = match selected_source(choice, &paths) {
                Some(Source::Builtin(template)) => {
                    format!("{}.{}", tr(template.label), template.extension)
                }
                Some(Source::File(path)) => glib::filename_display_basename(path).into(),
                None => String::new(),
            };
            let current = name.text();
            if current.is_empty() || current.as_str() == previous.borrow().as_str() {
                name.set_text(&suggestion);
                let stem = Path::new(&suggestion)
                    .file_stem()
                    .and_then(|part| part.to_str())
                    .unwrap_or(suggestion.as_str());
                name.select_region(0, stem.chars().count() as i32);
            }
            previous.replace(suggestion);
        });

        if let Some(directory) = directory {
            let weak_label = label.downgrade();
            let loaded = paths.clone();
            glib::spawn_future_local(async move {
                let result = gio::spawn_blocking(move || list(&directory)).await;
                let Some(label) = weak_label.upgrade() else {
                    return;
                };
                match result {
                    Ok(Ok(files)) => {
                        for path in &files {
                            model.append(&glib::filename_display_basename(path));
                        }
                        loaded.replace(files);
                    }
                    _ => label.set_tooltip_text(Some(tr("Не удалось прочитать папку шаблонов."))),
                }
            });
        }
        Self { choice, paths }
    }

    pub fn selected(&self) -> Option<Source> {
        selected_source(&self.choice, &self.paths.borrow())
    }
}

fn selected_source(choice: &gtk::DropDown, paths: &[PathBuf]) -> Option<Source> {
    let index = choice.selected().checked_sub(1)? as usize;
    if let Some(builtin) = BUILTINS.get(index) {
        return Some(Source::Builtin(builtin));
    }
    paths.get(index - BUILTINS.len()).cloned().map(Source::File)
}
