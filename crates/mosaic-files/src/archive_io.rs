#[path = "archive_io/extract.rs"]
mod extract;
#[path = "archive_io/reader.rs"]
mod reader;
#[path = "archive_io/writer.rs"]
mod writer;

pub use extract::{stage_member, unpack};
pub use reader::list;
use reader::member;
pub use writer::pack;

use rustix::fs::{CWD, Mode, OFlags, RenameFlags, open, renameat_with, statvfs};
use std::{
    fs::{self, File, OpenOptions},
    io::{self, BufReader, Read, Seek, Write},
    os::unix::fs::OpenOptionsExt,
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
};
use tempfile::{NamedTempFile, TempDir};
use zip::{
    CompressionMethod, ZipArchive, ZipReadOptions, ZipWriter,
    read::{ExtractOptions, SymlinkExtractAction, ZipFileEntry},
    result::ZipError,
    write::SimpleFileOptions,
};

const STAGING_PREFIX: &str = ".mosaic-archive-";

#[derive(Debug, PartialEq, Eq)]
pub enum Error {
    Cancelled,
    Conflict,
    Changed,
    Io,
    Invalid,
    NoSpace,
    UnsafePath,
    Unsupported,
}

impl From<io::Error> for Error {
    fn from(error: io::Error) -> Self {
        match error.kind() {
            io::ErrorKind::AlreadyExists => Self::Conflict,
            io::ErrorKind::StorageFull => Self::NoSpace,
            _ => Self::Io,
        }
    }
}

impl From<ZipError> for Error {
    fn from(error: ZipError) -> Self {
        match error {
            ZipError::Io(error) => error.into(),
            ZipError::UnsupportedArchive(_) => Self::Unsupported,
            _ => Self::Invalid,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Member {
    pub path: PathBuf,
    pub directory: bool,
    pub size: u64,
    pub compressed: u64,
    index: usize,
    crc32: u32,
}

fn check_cancel(cancel: &AtomicBool) -> Result<(), Error> {
    if cancel.load(Ordering::Relaxed) {
        return Err(Error::Cancelled);
    }
    Ok(())
}

fn regular_file(path: &Path) -> Result<File, Error> {
    let file = File::from(
        open(
            path,
            OFlags::RDONLY | OFlags::NONBLOCK | OFlags::CLOEXEC | OFlags::NOFOLLOW,
            Mode::empty(),
        )
        .map_err(io::Error::from)?,
    );
    if !file.metadata()?.is_file() {
        return Err(Error::UnsafePath);
    }
    Ok(file)
}

// Keep cancellation responsive during library reads, including ZIP extraction.
// Interrupted is retried by io::copy, so use a non-retryable error on cancellation.
struct Cancellable<'a, R>(R, &'a AtomicBool);

impl<R: Read> Read for Cancellable<'_, R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if self.1.load(Ordering::Relaxed) {
            return Err(io::Error::other("cancelled"));
        }
        self.0.read(buf)
    }
}

impl<R: Seek> Seek for Cancellable<'_, R> {
    fn seek(&mut self, pos: io::SeekFrom) -> io::Result<u64> {
        self.0.seek(pos)
    }
}

type Archive<'a> = ZipArchive<Cancellable<'a, BufReader<File>>>;

fn open_zip<'a>(path: &Path, cancel: &'a AtomicBool) -> Result<Archive<'a>, Error> {
    check_cancel(cancel)?;
    let result = ZipArchive::new(Cancellable(BufReader::new(regular_file(path)?), cancel));
    check_cancel(cancel)?;
    let zip = result?;
    if zip.has_duplicate_names() {
        return Err(Error::Conflict);
    }
    Ok(zip)
}

fn available_bytes(path: &Path) -> Result<u64, Error> {
    let space = statvfs(path).map_err(io::Error::from)?;
    Ok(space.f_bavail.saturating_mul(space.f_frsize))
}

fn copy(
    input: &mut impl Read,
    output: &mut impl Write,
    expected: u64,
    cancel: &AtomicBool,
) -> Result<(), Error> {
    let result = io::copy(
        &mut Cancellable(input.take(expected.saturating_add(1)), cancel),
        output,
    );
    check_cancel(cancel)?;
    if result? != expected {
        return Err(Error::Changed);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zip_round_trip_and_conflicts_leave_existing_data_intact() {
        let temp = tempfile::tempdir().unwrap();
        let source = temp.path().join("source");
        fs::create_dir_all(source.join("empty")).unwrap();
        fs::write(source.join("note.txt"), "Mosaic ZIP").unwrap();
        let archive = temp.path().join("backup.zip");
        let cancel = AtomicBool::new(false);
        pack(std::slice::from_ref(&source), &archive, &cancel).unwrap();

        assert_eq!(
            pack(std::slice::from_ref(&source), &archive, &cancel),
            Err(Error::Conflict)
        );
        let entries = list(&archive, &cancel).unwrap();
        let entry = entries.iter().find(|item| !item.directory).unwrap();
        let (_copy, opened) = stage_member(&archive, entry, temp.path(), &cancel).unwrap();
        assert_eq!(fs::read_to_string(opened).unwrap(), "Mosaic ZIP");

        let unpacked = unpack(&archive, temp.path(), &cancel).unwrap();
        assert!(unpacked.join("source/empty").is_dir());
        let file = unpacked.join("source/note.txt");
        assert_eq!(fs::read_to_string(&file).unwrap(), "Mosaic ZIP");
        fs::write(&file, "existing content").unwrap();
        assert_eq!(unpack(&archive, temp.path(), &cancel), Err(Error::Conflict));
        assert_eq!(fs::read_to_string(file).unwrap(), "existing content");
    }

    #[test]
    fn large_index_and_deep_paths_round_trip() {
        let temp = tempfile::tempdir().unwrap();
        let source = temp.path().join("tree");
        let deep = source.join("long-directory-name/".repeat(55));
        fs::create_dir_all(&deep).unwrap();
        fs::write(deep.join("note.txt"), "deep").unwrap();
        for i in 0..4097 {
            File::create(source.join(i.to_string())).unwrap();
        }
        let archive = temp.path().join("many.zip");
        let cancel = AtomicBool::new(false);
        pack(&[source], &archive, &cancel).unwrap();
        let entries = list(&archive, &cancel).unwrap();
        assert_eq!(entries.len(), 4097 + 56 + 1);
        let note = entries
            .iter()
            .find(|e| e.path.ends_with("note.txt"))
            .unwrap();
        let (_temp_copy, file) = stage_member(&archive, note, temp.path(), &cancel).unwrap();
        assert_eq!(fs::read_to_string(file).unwrap(), "deep");
        let output = unpack(&archive, temp.path(), &cancel).unwrap();
        assert_eq!(fs::read_to_string(output.join(&note.path)).unwrap(), "deep");
        assert!(output.join("tree/4096").is_file());
    }

    #[test]
    fn opens_entries_larger_than_the_previous_preview_limit() {
        let temp = tempfile::tempdir().unwrap();
        let source = temp.path().join("large.bin");
        let size = 65 * 1024 * 1024;
        File::create(&source).unwrap().set_len(size).unwrap();
        let archive = temp.path().join("large.zip");
        let cancel = AtomicBool::new(false);
        pack(&[source], &archive, &cancel).unwrap();
        let entries = list(&archive, &cancel).unwrap();
        assert_eq!(entries[0].size, size);
        let (_copy, opened) = stage_member(&archive, &entries[0], temp.path(), &cancel).unwrap();
        assert_eq!(opened.metadata().unwrap().len(), size);
    }

    #[test]
    fn library_codecs_work_for_preview_and_extraction() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("methods.zip");
        let mut writer = ZipWriter::new(File::create(&path).unwrap());
        for method in [CompressionMethod::Bzip2, CompressionMethod::Zstd] {
            writer
                .start_file(
                    format!("{method:?}"),
                    SimpleFileOptions::default().compression_method(method),
                )
                .unwrap();
            writer.write_all(b"payload").unwrap();
        }
        writer.finish().unwrap();
        let cancel = AtomicBool::new(false);
        let output = unpack(&path, temp.path(), &cancel).unwrap();
        for entry in list(&path, &cancel).unwrap() {
            let (_copy, file) = stage_member(&path, &entry, temp.path(), &cancel).unwrap();
            assert_eq!(fs::read(file).unwrap(), b"payload");
            assert_eq!(fs::read(output.join(entry.path)).unwrap(), b"payload");
        }
    }

    #[test]
    fn unsafe_entries_never_publish_a_partly_unpacked_archive() {
        let temp = tempfile::tempdir().unwrap();
        for symlink in [false, true] {
            let archive = temp.path().join("unsafe.zip");
            let mut writer = ZipWriter::new(File::create(&archive).unwrap());
            let options =
                SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
            writer.start_file("before.txt", options).unwrap();
            writer.write_all(b"already staged").unwrap();
            if symlink {
                writer.add_symlink("link", "../exit.txt", options).unwrap();
            } else {
                writer.start_file("../exit.txt", options).unwrap();
                writer.write_all(b"escape").unwrap();
            }
            writer.finish().unwrap();
            let cancel = AtomicBool::new(false);
            assert_eq!(
                unpack(&archive, temp.path(), &cancel),
                Err(Error::UnsafePath)
            );
            assert_eq!(fs::read_dir(temp.path()).unwrap().count(), 1);
        }
    }

    #[test]
    fn cancelled_operations_leave_no_output_and_copy_checks_at_chunk_boundaries() {
        struct CancelAfterRead<'a>(&'a AtomicBool);

        impl Read for CancelAfterRead<'_> {
            fn read(&mut self, output: &mut [u8]) -> io::Result<usize> {
                output[0] = 42;
                self.0.store(true, Ordering::Relaxed);
                Ok(1)
            }
        }

        let cancel = AtomicBool::new(false);
        let mut input = CancelAfterRead(&cancel);
        assert_eq!(
            copy(&mut input, &mut Vec::new(), 2, &cancel),
            Err(Error::Cancelled)
        );
        let temp = tempfile::tempdir().unwrap();
        let archive = temp.path().join("cancel.zip");
        assert_eq!(pack(&[], &archive, &cancel), Err(Error::Cancelled));
        assert_eq!(
            unpack(&archive, temp.path(), &cancel),
            Err(Error::Cancelled)
        );
        assert_eq!(fs::read_dir(temp.path()).unwrap().count(), 0);
    }
}
