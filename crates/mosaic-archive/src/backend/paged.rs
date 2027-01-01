//! Private on-disk header snapshot. The host never parses a codec-controlled SQLite database;
//! every query uses an isolated reader and emits at most one page of validated metadata.
use super::{Entry, error, protocol, stamp};
use serde::Deserialize;
use serde_json::json;
use std::{io, path::Path, sync::atomic::AtomicBool};
use tempfile::NamedTempFile;

const BUDGET: u64 = 256 << 20;
const ROW_LIMIT: u64 = 2_000_000;
pub const PAGE_ROWS: usize = 256;

pub struct PagedCatalog {
    db: NamedTempFile,
    pub total: u64,
    pub format: String,
}
#[derive(Default)]
pub struct HeaderPage {
    pub entries: Vec<Entry>,
    pub next: Option<u64>,
}
impl PagedCatalog {
    pub fn build(path: &Path, password: Option<&str>, cancel: &AtomicBool) -> io::Result<Self> {
        let paths = protocol::parts(path)?;
        let stamps = || {
            paths
                .iter()
                .map(|p| stamp(p))
                .collect::<io::Result<Vec<_>>>()
        };
        let before = stamps()?;
        let db = tempfile::Builder::new()
            .prefix("mosaic-index-")
            .tempfile()?;
        let free = rustix::fs::fstatvfs(db.as_file())?;
        let max_bytes = BUDGET.min(
            free.f_bavail
                .saturating_mul(free.f_frsize)
                .saturating_sub(64 << 20),
        );
        if max_bytes < 4 << 20 {
            return Err(io::Error::from(io::ErrorKind::StorageFull));
        }
        let limits = crate::security::Limits {
            max_bytes,
            ..Default::default()
        };
        let mut summary = None;
        #[derive(Deserialize)]
        struct Summary {
            count: u64,
            format: String,
        }
        protocol::call(
            &paths,
            Some(db.path()),
            json!({"op":"index","inputs":paths.len(),"password":password}),
            cancel,
            Some(&limits),
            |tag, b| {
                match tag {
                    b'P' => return Ok(()),
                    b'A' if summary.is_none() => {
                        let s: Summary = serde_json::from_slice(b)?;
                        if s.count > ROW_LIMIT || s.format.len() > 256 {
                            return Err(error("Invalid header index"));
                        }
                        summary = Some(s);
                    }
                    _ => return Err(error("Unexpected index response")),
                }
                Ok(())
            },
        )?;
        let summary = summary.ok_or_else(|| error("Incomplete header index"))?;
        if stamps()? != before || db.as_file().metadata()?.len() > max_bytes {
            return Err(error("Archive changed or index exceeded its budget"));
        }
        Ok(Self {
            db,
            total: summary.count,
            format: summary.format,
        })
    }
    pub fn page(&self, cursor: u64, query: &str, cancel: &AtomicBool) -> io::Result<HeaderPage> {
        if query.len() > 1024 || cursor > self.total {
            return Err(error("Invalid page filter"));
        }
        let mut page = HeaderPage::default();
        let mut ended = false;
        let mut bytes = 0;
        #[derive(Deserialize)]
        struct More {
            next: Option<u64>,
        }
        protocol::call(
            &[self.db.path().into()],
            None,
            json!({"op":"index_page","inputs":1,"cursor":cursor,"query":query,"limit":PAGE_ROWS}),
            cancel,
            None,
            |tag, b| {
                match tag {
                    b'E' if !ended && page.entries.len() < PAGE_ROWS => {
                        bytes += b.len();
                        if bytes > 4 << 20 {
                            return Err(error("Header page exceeds memory budget"));
                        }
                        let e = super::jobs::valid_entry(b)?;
                        if e.id < cursor
                            || e.id >= self.total
                            || page.entries.last().is_some_and(|p| p.id >= e.id)
                        {
                            return Err(error("Invalid page index"));
                        }
                        page.entries.push(e);
                    }
                    b'A' if !ended => {
                        let next = serde_json::from_slice::<More>(b)?.next;
                        if next.is_some_and(|n| {
                            n >= self.total
                                || page.entries.len() != PAGE_ROWS
                                || page.entries.last().is_none_or(|p| p.id >= n)
                        }) {
                            return Err(error("Invalid next page"));
                        }
                        page.next = next;
                        ended = true;
                    }
                    _ => return Err(error("Unexpected page response")),
                }
                Ok(())
            },
        )?;
        if !ended {
            return Err(error("Incomplete header page"));
        }
        Ok(page)
    }
}
