//! Archive engine boundary. Only explicit inputs and an empty staging file enter the helper.
use serde::{Deserialize, Serialize};
use std::{
    io,
    path::{Path, PathBuf},
    sync::atomic::AtomicBool,
};
mod capability_matrix;
mod edit_access;
pub use edit_access::writable_existing_archive;
#[path = "backend/jobs.rs"]
mod jobs;
mod paged;
pub use capability_matrix::{
    Availability, FormatOperation, format_availability, opened_availability,
};
pub use paged::{HeaderPage, PAGE_ROWS, PagedCatalog};
#[path = "backend/protocol.rs"]
mod protocol;
pub use jobs::{
    CreateEvent, Stamp, create, create_checked, drop_plan, inspect, repair_rar, sync_plan, test,
    update, update_detailed, update_for_snapshot, visit, visit_with_limits,
};
pub(crate) use jobs::{stamp, update_if_unchanged};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Format {
    #[default]
    Zip,
    SevenZip,
    Rar,
    Tar,
    TarGz,
    TarXz,
    TarZst,
    TarBz2,
    TarLz4,
}
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default, deny_unknown_fields)]
pub struct MemberSelection {
    pub include: Vec<String>,
    pub exclude: Vec<String>,
    pub flat: bool,
    pub skip_temporary: bool,
    pub modified_from: Option<i64>,
    pub modified_through: Option<i64>,
}
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct CreateOptions {
    pub selection: MemberSelection,
    pub recovery_percent: Option<u8>,
    pub memory_mib: Option<u32>,
    pub format: Format,
    pub level: Option<u8>,
    pub method: Option<String>,
    pub threads: Option<u16>,
    pub solid: Option<bool>,
    pub dictionary_bytes: Option<u64>,
    pub volume_bytes: Option<u64>,
    pub encrypt_names: bool,
    pub comment: Option<String>,
}
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Capabilities {
    pub read: bool,
    pub create: bool,
    pub update: bool,
    pub encrypt: bool,
    pub encrypt_names: bool,
    pub volumes: bool,
}
#[derive(Clone, Debug, Deserialize, Serialize, Default)]
pub struct Entry {
    pub id: u64,
    pub path: String,
    pub kind: String,
    pub size: Option<u64>,
    pub compressed: Option<u64>,
    pub modified: Option<i64>,
    pub created: Option<i64>,
    pub method: Option<String>,
    pub crc32: Option<u32>,
    pub mode: Option<u32>,
    pub owner: Option<String>,
    pub encrypted: Option<bool>,
    pub comment: Option<String>,
}
#[derive(Clone, Debug, Default)]
pub struct Catalog {
    pub format: String,
    pub filters: Vec<String>,
    pub entries: Vec<Entry>,
    pub total_size: Option<u64>,
    pub archive_size: u64,
    pub capabilities: Capabilities,
    pub comment: Option<String>,
    pub comment_lossy: bool,
}
pub enum Event<'a> {
    Entry(&'a Entry),
    Data(&'a [u8]),
    End,
}
#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AddMode {
    OnlyNew,
    Replace,
    Newer,
}
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SyncPlan {
    pub added: Vec<String>,
    pub replaced: Vec<String>,
    pub removed: Vec<String>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DropConflict {
    pub name: String,
    pub size: u64,
    pub prior_size: u64,
    pub date: String,
    pub prior_date: String,
    modified_ns: i64,
    inode: u64,
    device: u64,
    prior_crc: u32,
}
#[derive(Clone, Copy, Debug, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum DropChoice {
    Skip,
    Replace,
    Rename,
}
#[derive(Clone, Debug, Serialize)]
pub struct DropDecision {
    pub row: DropConflict,
    pub action: DropChoice,
}
#[derive(Clone, Debug)]
pub enum Change {
    SetComment {
        comment: String,
    },
    Synchronize {
        sources: Vec<PathBuf>,
        confirmed: SyncPlan,
    },
    NewFolder {
        path: String,
    },
    Add {
        sources: Vec<PathBuf>,
        mode: AddMode,
    },
    AddAt {
        sources: Vec<PathBuf>,
        prefix: String,
        decisions: Vec<DropDecision>,
        manifest: String,
    },
    Relocate {
        roots: Vec<String>,
        prefix: String,
        move_entries: bool,
    },
    Remove {
        ids: Vec<u64>,
    },
    Rename {
        id: u64,
        new_path: String,
    },
    Replace {
        id: u64,
        source: PathBuf,
    },
}
/// Packaged engine summary. An individual member may expose fewer fields than its container.
pub const FORMATS_AND_LICENSES: &str = "libarchive (BSD family): ZIP, 7z, TAR+gzip/bzip2/xz/zstd/lz4; read-only RAR/RAR5, CAB, CPIO, AR/DEB, ISO, LHA, XAR and supported compressed streams. JAR/APK are ZIP containers, never installed. Official 7-Zip (LGPL and BSD components; free Nix build without unRAR): 7z solid compression, encrypted headers, ARJ/WIM reading. Python ZIP (PSF): plain ZIP member editing. ZIP AES uses libarchive and its packaged cryptographic provider. RARLAB writing is optional: an explicitly configured official CLI can write and test single RAR5 files with optional solid mode and a recovery record. No proprietary executable is bundled. Checksums are not signatures.";
pub fn rar_writer_enabled() -> bool {
    format_availability(Format::Rar, FormatOperation::Create) == Availability::Available
}
pub fn capabilities(f: Format) -> Capabilities {
    capability_matrix::project(f)
}
pub fn supports_dictionary(f: Format, method: Option<&str>) -> bool {
    f == Format::SevenZip
        && option_env!("MOSAIC_ARCHIVE_SEVENZIP") == Some("1")
        && protocol::available()
        && matches!(method, None | Some("lzma1" | "lzma2"))
}
pub fn supports_comment(f: Format) -> bool {
    format_availability(f, FormatOperation::Comment) == Availability::Available
}
pub fn methods(f: Format) -> Vec<&'static str> {
    match f {
        Format::Zip if option_env!("MOSAIC_ARCHIVE_SEVENZIP") == Some("1") => {
            vec!["deflate", "store", "deflate64", "bzip2", "lzma", "ppmd"]
        }
        Format::Zip => vec!["deflate", "store"],
        Format::SevenZip => vec!["lzma2", "lzma1", "deflate", "bzip2", "ppmd", "store"],
        Format::Rar => vec!["rar", "store"],
        Format::Tar => vec!["store"],
        Format::TarGz => vec!["gzip"],
        Format::TarXz => vec!["xz"],
        Format::TarZst => vec!["zstd"],
        Format::TarBz2 => vec!["bzip2"],
        Format::TarLz4 => vec!["lz4"],
    }
}
pub fn level_range(f: Format, method: Option<&str>) -> Option<(u8, u8)> {
    if f == Format::Tar || method == Some("store") {
        None
    } else if f == Format::Rar {
        Some((0, 5))
    } else if matches!(f, Format::TarBz2 | Format::TarLz4 | Format::TarZst) {
        Some((1, 9))
    } else {
        Some((0, 9))
    }
}
fn error(msg: &'static str) -> io::Error {
    io::Error::other(msg)
}
fn invalid(msg: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, msg)
}

#[cfg(test)]
#[path = "backend/tests.rs"]
mod tests;

/// All ordered files selected for this archive; also used to protect source volumes during extraction.
pub fn source_parts(path: &Path) -> io::Result<Vec<PathBuf>> {
    protocol::parts(path)
}
