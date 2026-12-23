use super::*;

fn error(code: gio::IOErrorEnum, message: &str) -> glib::Error {
    glib::Error::new(code, message)
}

pub(super) async fn query_info(file: &gio::File) -> Result<gio::FileInfo, glib::Error> {
    file.query_info_future(
        ATTRIBUTES,
        gio::FileQueryInfoFlags::NOFOLLOW_SYMLINKS,
        glib::Priority::DEFAULT,
    )
    .await
}

#[derive(Debug, PartialEq, Eq)]
pub(super) struct Version {
    etag: glib::GString,
    identity: Option<glib::GString>,
}

impl Version {
    fn from_info(info: &gio::FileInfo) -> Result<Self, glib::Error> {
        if info.file_type() != gio::FileType::Regular {
            return Err(error(
                gio::IOErrorEnum::NotRegularFile,
                tr("Редактор открывает обычные файлы. Для ссылки выберите исходный файл."),
            ));
        }
        let etag = info
            .etag()
            .filter(|value| !value.is_empty())
            .ok_or_else(|| {
                error(
                    gio::IOErrorEnum::NotSupported,
                    tr("Система не вернула версию файла для безопасного сохранения."),
                )
            })?;
        Ok(Self {
            etag,
            identity: info.attribute_string("id::file"),
        })
    }
}

#[derive(Debug)]
pub(super) struct Document {
    pub(super) text: String,
    pub(super) version: Version,
}

fn changed() -> glib::Error {
    error(
        gio::IOErrorEnum::WrongEtag,
        tr("Файл изменился в другом приложении. Откройте его заново перед сохранением."),
    )
}

fn text_limit() -> glib::Error {
    error(
        gio::IOErrorEnum::MessageTooLarge,
        tr("Редактор поддерживает текстовые файлы до 1 МиБ."),
    )
}

pub(super) async fn read_document(
    file: &gio::File,
    info: &gio::FileInfo,
) -> Result<Document, glib::Error> {
    let version = Version::from_info(info)?;
    if info.size() > MAX_TEXT_BYTES as i64 {
        return Err(text_limit());
    }
    let stream = file.read_future(glib::Priority::DEFAULT).await?;
    let opened = stream
        .query_info_future(ATTRIBUTES, glib::Priority::DEFAULT)
        .await?;
    if Version::from_info(&opened)? != version {
        return Err(changed());
    }
    let mut bytes = Vec::new();
    loop {
        let chunk = stream
            .read_bytes_future(
                (MAX_TEXT_BYTES + 1 - bytes.len()).min(64 * 1024),
                glib::Priority::DEFAULT,
            )
            .await?;
        if chunk.is_empty() {
            break;
        }
        bytes.extend_from_slice(&chunk);
        if bytes.len() > MAX_TEXT_BYTES {
            return Err(text_limit());
        }
    }
    if Version::from_info(&query_info(file).await?)? != version {
        return Err(changed());
    }
    let text = String::from_utf8(bytes)
        .ok()
        .filter(|text| !text.contains('\0'))
        .ok_or_else(|| {
            error(
                gio::IOErrorEnum::InvalidData,
                tr("Редактор поддерживает текстовые файлы в UTF-8."),
            )
        })?;
    Ok(Document { text, version })
}

pub(super) async fn save_document(
    file: &gio::File,
    text: String,
    version: &Version,
) -> Result<Option<Version>, glib::Error> {
    if text.len() > MAX_TEXT_BYTES {
        return Err(text_limit());
    }
    if Version::from_info(&query_info(file).await?)? != *version {
        return Err(changed());
    }
    let (saved, _) = file
        .replace_contents_future(
            text.into_bytes(),
            Some(&version.etag),
            false,
            gio::FileCreateFlags::NONE,
        )
        .await
        .map_err(|(_, error)| error)?;
    // The admin backend may omit the new ETag when closing the write stream.
    let confirmed = async { read_document(file, &query_info(file).await?).await }.await;
    Ok(confirmed
        .ok()
        .filter(|doc| doc.text.as_bytes() == saved)
        .map(|doc| doc.version))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        ffi::OsStr, fs, os::unix::ffi::OsStrExt, os::unix::fs::PermissionsExt, path::PathBuf,
    };

    struct TestDirectory(PathBuf);

    impl TestDirectory {
        fn new() -> Self {
            Self(glib::mkdtemp(std::env::temp_dir().join("mosaic-admin-test-XXXXXX")).unwrap())
        }
    }

    impl Drop for TestDirectory {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn admin_uri_keeps_non_utf8_filename_and_escapes_delimiters() {
        let path = OsStr::from_bytes(b"/example/notes %?#\xff");
        let original = gio::File::for_path(path);
        let uri = target(&original).unwrap().uri();
        assert_eq!(uri, "admin:///example/notes%20%25%3F%23%FF");
        assert!(target(&gio::File::for_uri("smb://example/share")).is_none());
    }

    #[test]
    fn editor_round_trips_bytes_and_preserves_mode() {
        let directory = TestDirectory::new();
        let path = directory.0.join("notes");
        fs::write(&path, "old\r\n").unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o640)).unwrap();
        let file = gio::File::for_path(&path);
        glib::MainContext::new().block_on(async {
            let document = read_document(&file, &query_info(&file).await.unwrap())
                .await
                .unwrap();
            assert_eq!(document.text, "old\r\n");
            let next = save_document(&file, "new\r\n".into(), &document.version)
                .await
                .unwrap()
                .unwrap();
            save_document(&file, "ещё\r\n".into(), &next)
                .await
                .unwrap()
                .unwrap();
        });
        assert_eq!(fs::read(&path).unwrap(), "ещё\r\n".as_bytes());
        assert_eq!(
            fs::metadata(&path).unwrap().permissions().mode() & 0o777,
            0o640
        );
    }

    #[test]
    fn editor_preserves_a_file_modified_or_removed_since_reading() {
        let directory = TestDirectory::new();
        let path = directory.0.join("notes");
        fs::write(&path, "old").unwrap();
        let file = gio::File::for_path(&path);
        glib::MainContext::new().block_on(async {
            let document = read_document(&file, &query_info(&file).await.unwrap())
                .await
                .unwrap();
            fs::write(&path, "external change").unwrap();
            let error = save_document(&file, "edited".into(), &document.version)
                .await
                .unwrap_err();
            assert!(error.matches(gio::IOErrorEnum::WrongEtag));
            assert_eq!(fs::read(&path).unwrap(), b"external change");
            fs::remove_file(&path).unwrap();
            let error = save_document(&file, "edited".into(), &document.version)
                .await
                .unwrap_err();
            assert!(error.matches(gio::IOErrorEnum::NotFound));
            assert!(!path.exists());
        });
    }

    #[test]
    fn editor_rejects_binary_large_and_symlink_targets() {
        let directory = TestDirectory::new();
        let path = directory.0.join("notes");
        let file = gio::File::for_path(&path);
        glib::MainContext::new().block_on(async {
            for bytes in [
                b"binary\x00".as_slice(),
                b"invalid\xff",
                &vec![b'x'; MAX_TEXT_BYTES + 1],
            ] {
                fs::write(&path, bytes).unwrap();
                assert!(
                    read_document(&file, &query_info(&file).await.unwrap())
                        .await
                        .is_err()
                );
            }
            let link_path = directory.0.join("link");
            std::os::unix::fs::symlink(&path, &link_path).unwrap();
            let link = gio::File::for_path(&link_path);
            let error = read_document(&link, &query_info(&link).await.unwrap())
                .await
                .unwrap_err();
            assert!(error.matches(gio::IOErrorEnum::NotRegularFile));
        });
    }
}
