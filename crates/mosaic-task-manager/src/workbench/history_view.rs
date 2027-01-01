//! Numeric app history is sorted without parsing a translated label; export includes only the displayed rows.
use super::history::{HistoryRow, Summary};
use crate::locale::t;
use gtk::{gio, glib, prelude::*};
use std::{cell::RefCell, rc::Rc};
#[derive(Clone)]
pub(super) struct HistoryView {
    pub root: gtk::Box,
    list: gio::ListStore,
    select: gtk::SingleSelection,
    status: gtk::Label,
    gaps: gtk::Label,
    export: gtk::Button,
    data: Rc<RefCell<Option<Summary>>>,
    query: Rc<RefCell<String>>,
}
fn stamps(ts: u64) -> String {
    i64::try_from(ts)
        .ok()
        .and_then(|i| glib::DateTime::from_unix_utc(i).ok())
        .and_then(|d| d.format("%F %T UTC").ok())
        .map_or_else(|| "—".into(), |s| s.to_string())
}
fn shown(row: &HistoryRow, col: usize) -> String {
    if col == 0 {
        return row.name.clone();
    }
    let Some(n) = row.value(col) else {
        return "—".into();
    };
    match col {
        1 | 2 => format!("{n:.1} {}", t("с", "s")),
        3..=5 => super::quick::fmt(n, "B"),
        6 | 7 => format!("{:.1} {}", n / 1024., t("МиБ", "MiB")),
        8 => format!("{n:.1}%"),
        _ => "—".into(),
    }
}
fn tsv_str(s: &str) -> String {
    let s = s.replace(['\n', '\r', '\t'], " ");
    if s.trim_start().starts_with(['=', '+', '-', '@']) {
        format!("'{s}")
    } else {
        s
    }
}
impl HistoryView {
    pub fn new(window: &gtk::ApplicationWindow) -> Self {
        let root = gtk::Box::new(gtk::Orientation::Vertical, 5);
        let status = gtk::Label::builder()
            .wrap(true)
            .xalign(0.)
            .selectable(true)
            .build();
        root.append(&status);
        let expand = gtk::Expander::builder()
            .label(t("Периоды без наблюдений", "Observation gaps"))
            .build();
        let gaps = gtk::Label::builder()
            .wrap(true)
            .xalign(0.)
            .selectable(true)
            .build();
        expand.set_child(Some(&gaps));
        root.append(&expand);
        let list = gio::ListStore::new::<glib::BoxedAnyObject>();
        let sorted = gtk::SortListModel::new(Some(list.clone()), None::<gtk::Sorter>);
        let select = gtk::SingleSelection::new(Some(sorted.clone()));
        select.set_autoselect(false);
        select.set_can_unselect(true);
        let view = gtk::ColumnView::new(Some(select.clone()));
        for (i, (caption, width)) in [
            (t("Приложение", "Application"), 205),
            (t("Наблюдалось", "Observed"), 111),
            (t("Время ЦП", "CPU time"), 104),
            (t("Ввод-вывод", "I/O total"), 105),
            (t("TCP: приём", "TCP received"), 105),
            (t("TCP: передача", "TCP sent"), 105),
            (t("Средняя память", "Mean memory"), 116),
            (t("Пик памяти", "Peak memory"), 114),
            ("GPU", 78),
        ]
        .into_iter()
        .enumerate()
        {
            let factory = gtk::SignalListItemFactory::new();
            factory.connect_setup(move |_, obj| {
                let item = obj.downcast_ref::<gtk::ListItem>().unwrap();
                let line = gtk::Box::new(gtk::Orientation::Horizontal, 5);
                if i == 0 {
                    let icon = gtk::Image::new();
                    icon.set_pixel_size(18);
                    line.append(&icon);
                }
                let label = gtk::Label::builder()
                    .xalign(if i == 0 { 0. } else { 1. })
                    .hexpand(true)
                    .ellipsize(gtk::pango::EllipsizeMode::End)
                    .margin_top(4)
                    .margin_bottom(4)
                    .margin_start(5)
                    .margin_end(5)
                    .build();
                if i != 0 {
                    label.add_css_class("task-number");
                }
                line.append(&label);
                item.set_child(Some(&line));
            });
            factory.connect_bind(move |_, obj| {
                let item = obj.downcast_ref::<gtk::ListItem>().unwrap();
                let (Some(row), Some(line)) = (
                    item.item().and_downcast::<glib::BoxedAnyObject>(),
                    item.child().and_downcast::<gtk::Box>(),
                ) else {
                    return;
                };
                let row = row.borrow::<HistoryRow>();
                let text = shown(&row, i);
                if let Some(label) = line.last_child().and_downcast::<gtk::Label>() {
                    label.set_text(&text);
                    label.set_tooltip_text(Some(if i == 0 { &row.id } else { &text }));
                }
                if i == 0
                    && let Some(im) = line.first_child().and_downcast::<gtk::Image>()
                {
                    if let Some(icon) = row
                        .icon
                        .as_deref()
                        .and_then(|s| gio::Icon::for_string(s).ok())
                    {
                        im.set_from_gicon(&icon);
                    } else {
                        im.set_icon_name(Some("application-x-executable-symbolic"));
                    }
                }
            });
            let c = gtk::ColumnViewColumn::new(Some(caption), Some(factory));
            c.set_resizable(true);
            c.set_fixed_width(width);
            c.set_expand(i == 0);
            c.set_sorter(Some(&gtk::CustomSorter::new(move |a, b| {
                let a = a
                    .downcast_ref::<glib::BoxedAnyObject>()
                    .unwrap()
                    .borrow::<HistoryRow>();
                let b = b
                    .downcast_ref::<glib::BoxedAnyObject>()
                    .unwrap()
                    .borrow::<HistoryRow>();
                let order = if i == 0 {
                    a.name.to_lowercase().cmp(&b.name.to_lowercase())
                } else {
                    a.value(i)
                        .partial_cmp(&b.value(i))
                        .unwrap_or(std::cmp::Ordering::Equal)
                };
                order
                    .then_with(|| a.id.cmp(&b.id))
                    .then_with(|| a.desktop.cmp(&b.desktop))
                    .into()
            })));
            view.append_column(&c);
            if i == 2 {
                view.sort_by_column(Some(&c), gtk::SortType::Descending);
            }
        }
        sorted.set_sorter(view.sorter().as_ref());
        root.append(
            &gtk::ScrolledWindow::builder()
                .child(&view)
                .vexpand(true)
                .build(),
        );
        let export = gtk::Button::with_label(t("Экспорт таблицы…", "Export table…"));
        export.set_halign(gtk::Align::Start);
        export.set_sensitive(false);
        root.append(&export);
        let this = Self {
            root,
            list,
            select,
            status,
            gaps,
            export: export.clone(),
            data: Default::default(),
            query: Default::default(),
        };
        let win = window.downgrade();
        let sorted = sorted.downgrade();
        let period = this.data.clone();
        export.connect_clicked(move |_|{
            let (Some(win),Some(sorted))=(win.upgrade(),sorted.upgrade()) else{return};
            let from=period.borrow().as_ref().map(|s|stamps(s.from_day.saturating_mul(86400))).unwrap_or_default();
            let mut out=String::from("period_start_utc\tidentity_source\tapplication_id_or_name\tdisplay_name\tobserved_s\tcpu_s\tio_B\ttcp_rx_B\ttcp_tx_B\tmean_rss_KiB\tpeak_rss_KiB\tgpu_pct\n");
            for n in 0..sorted.n_items(){
                if let Some(row)=sorted.item(n).and_downcast::<glib::BoxedAnyObject>(){
                    let r=row.borrow::<HistoryRow>();
                    let mut fields=vec![from.clone(),if r.desktop{"desktop-id"}else{"name"}.into(),tsv_str(&r.id),tsv_str(&r.name)];
                    fields.extend((1..=8).map(|i|r.value(i).map_or_else(String::new,|v|v.to_string())));
                    out.push_str(&fields.join("\t"));out.push('\n');
                }
            }
            glib::spawn_future_local(async move{
                let save=gtk::FileDialog::builder().title(t("Сохранить таблицу","Save table")).initial_name("mosaic-app-history.tsv").build();
                if let Ok(file)=save.save_future(Some(&win)).await && let Err((_,err))=file.replace_contents_future(out.into_bytes(),None,false,gio::FileCreateFlags::NONE).await {
                    super::show_text(&win,t("Не удалось сохранить","Could not save"),&err.to_string());
                }
            });
        });
        this
    }
    pub fn search(&self, query: &str) {
        if *self.query.borrow() != query {
            *self.query.borrow_mut() = query.into();
            self.refresh();
        }
    }
    pub fn update(&self, s: &Summary) {
        if self.data.borrow().as_ref() != Some(s) {
            *self.data.borrow_mut() = Some(s.clone());
            self.refresh();
        }
    }
    fn refresh(&self) {
        let data = self.data.borrow();
        let Some(data) = data.as_ref() else { return };
        let q = self.query.borrow();
        let identity = |r: &HistoryRow| (r.desktop, r.id.clone());
        let old = self
            .select
            .selected_item()
            .and_downcast::<glib::BoxedAnyObject>()
            .map(|r| identity(&r.borrow()));
        let rows = data
            .rows
            .iter()
            .filter(|r| {
                q.is_empty()
                    || r.name.to_lowercase().contains(q.as_str())
                    || r.id.to_lowercase().contains(q.as_str())
            })
            .collect::<Vec<_>>();
        let current = (0..self.list.n_items())
            .filter_map(|n| self.list.item(n).and_downcast::<glib::BoxedAnyObject>())
            .collect::<Vec<_>>();
        let prefix = current
            .iter()
            .zip(&rows)
            .take_while(|(a, b)| *a.borrow::<HistoryRow>() == ***b)
            .count();
        let suffix = current[prefix..]
            .iter()
            .rev()
            .zip(rows[prefix..].iter().rev())
            .take_while(|(a, b)| *a.borrow::<HistoryRow>() == ***b)
            .count();
        let objects = rows[prefix..rows.len() - suffix]
            .iter()
            .map(|r| glib::BoxedAnyObject::new((**r).clone()))
            .collect::<Vec<_>>();
        if !objects.is_empty() || current.len() > prefix + suffix {
            self.list.splice(
                prefix as u32,
                (current.len() - prefix - suffix) as u32,
                &objects,
            );
        }
        if let Some(old) = old {
            let at = (0..self.select.n_items()).find(|&n| {
                self.select
                    .item(n)
                    .and_downcast::<glib::BoxedAnyObject>()
                    .is_some_and(|r| {
                        let v = r.borrow::<HistoryRow>();
                        v.id == old.1 && v.desktop == old.0
                    })
            });
            self.select
                .set_selected(at.unwrap_or(gtk::INVALID_LIST_POSITION));
        }
        self.export.set_sensitive(!rows.is_empty());
        let empt = if rows.is_empty() {
            t(" · Нет записей", " · No entries")
        } else {
            ""
        };
        self.status.set_text(&format!(
            "{}: {} · {}: {} · {}: {}{}",
            t("С начала периода", "Period starts"),
            stamps(data.from_day.saturating_mul(86400)),
            t(
                "Первое наблюдение в этом сеансе",
                "First observation this session"
            ),
            data.started.map_or_else(|| "—".into(), stamps),
            t("Строк", "Rows"),
            rows.len(),
            empt
        ));
        let mut gaps = vec![
            t(
                "Только этот сеанс. В старых записях границы интервалов не сохранялись.",
                "This session only. Interval boundaries were not recorded in older records.",
            )
            .to_owned(),
        ];
        if data.older_gaps > 0 {
            gaps.push(format!(
                "{}: {}",
                t("Более ранних перерывов", "Earlier gaps"),
                data.older_gaps
            ));
        }
        for &(from, to) in &data.gaps {
            gaps.push(format!(
                "{} → {}",
                stamps(from),
                to.map_or_else(|| t("нет наблюдения", "not observing").into(), stamps)
            ));
        }
        if data.gaps.is_empty() {
            gaps.push(
                t(
                    "Перерывы не зарегистрированы.",
                    "No interruptions recorded.",
                )
                .into(),
            );
        }
        self.gaps.set_text(&gaps.join("\n"));
    }
}
