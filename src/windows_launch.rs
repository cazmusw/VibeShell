use crate::files_locale::tr;
use gtk::{gio, glib, prelude::*};
use std::{
    cell::RefCell,
    path::{Path, PathBuf},
    rc::Rc,
    time::Duration,
};

pub enum FolderAccess {
    ReadOnly(PathBuf),
    ReadWrite(PathBuf),
}

pub fn executable(file: &gio::File) -> Option<PathBuf> {
    file.path().filter(|path| {
        path.extension()
            .is_some_and(|extension| extension.eq_ignore_ascii_case("exe"))
    })
}

pub async fn launch(path: &Path, grant: Option<&FolderAccess>) -> Result<(), glib::Error> {
    if rustix::process::geteuid().is_root() {
        return Err(glib::Error::new(
            gio::IOErrorEnum::PermissionDenied,
            tr("Запустите проводник от обычного пользователя."),
        ));
    }
    let file = gio::File::for_path(path);
    let info = file
        .query_info_future(
            "standard::type,access::can-read",
            gio::FileQueryInfoFlags::NONE,
            glib::Priority::DEFAULT,
        )
        .await?;
    if info.file_type() != gio::FileType::Regular || !info.boolean("access::can-read") {
        return Err(glib::Error::new(
            gio::IOErrorEnum::PermissionDenied,
            tr("Выберите доступный для чтения локальный файл .exe."),
        ));
    }
    let runner = glib::find_program_in_path("mosaic-umu-run")
        .or_else(|| {
            // install.sh prepares the next system generation without changing
            // the PATH inherited by existing graphical applications.
            [
                "/run/current-system/sw/bin/mosaic-umu-run",
                "/nix/var/nix/profiles/system/sw/bin/mosaic-umu-run",
            ]
            .into_iter()
            .find_map(glib::find_program_in_path)
        })
        .ok_or_else(|| {
            glib::Error::new(
                gio::IOErrorEnum::NotFound,
                tr("Установите запуск Windows-приложений в песочнице через NIXOS-CONFIG."),
            )
        })?;
    let mut args = vec![runner.as_os_str()];
    if let Some(grant) = grant {
        let (option, folder) = match grant {
            FolderAccess::ReadOnly(folder) => ("--read-only", folder),
            FolderAccess::ReadWrite(folder) => ("--read-write", folder),
        };
        args.extend([std::ffi::OsStr::new(option), folder.as_os_str()]);
    }
    args.extend([std::ffi::OsStr::new("--"), path.as_os_str()]);
    wait_for_windows_launcher(&args).await
}

async fn wait_for_windows_launcher(args: &[&std::ffi::OsStr]) -> Result<(), glib::Error> {
    const STDERR_LIMIT: usize = 4096;
    let launcher = gio::SubprocessLauncher::new(gio::SubprocessFlags::STDERR_PIPE);
    let process = launcher.spawn(args)?;
    let Some(stderr) = process.stderr_pipe() else {
        return process.wait_check_future().await;
    };
    let output = Rc::new(RefCell::new(Vec::new()));
    let tail = output.clone();
    let mut reader = glib::spawn_future_local(async move {
        while let Ok(bytes) = stderr
            .read_bytes_future(STDERR_LIMIT, glib::Priority::DEFAULT)
            .await
        {
            if bytes.is_empty() {
                break;
            }
            let mut tail = tail.borrow_mut();
            let overflow = (tail.len() + bytes.len()).saturating_sub(STDERR_LIMIT);
            tail.drain(..overflow);
            tail.extend_from_slice(&bytes);
        }
    });

    let result = process.wait_check_future().await;
    if result.is_err() {
        // A descendant can still hold the pipe open after the launcher exits.
        futures_lite::future::race(
            async {
                let _ = (&mut reader).await;
            },
            glib::timeout_future(Duration::from_millis(150)),
        )
        .await;
    }
    reader.abort();

    result.map_err(|error| {
        let output = String::from_utf8_lossy(&output.borrow()).into_owned();
        let output: String = output
            .chars()
            .filter(|&ch| ch == '\n' || ch == '\t' || !ch.is_control())
            .collect();
        let output = output.trim();
        if output.is_empty() {
            return error;
        }
        let char_start = output.char_indices().rev().nth(639).map_or(0, |(i, _)| i);
        let line_start = output.rmatch_indices('\n').nth(4).map_or(0, |(i, _)| i + 1);
        let tail = output[char_start.max(line_start)..].trim_start();
        glib::Error::with_domain(
            error.domain(),
            error.code(),
            &format!("{}\n{tail}", error.message()),
        )
    })
}

#[cfg(test)]
mod windows_launch_tests {
    use super::*;
    use std::ffi::OsStr;

    #[test]
    fn launcher_failure_includes_a_bounded_stderr_tail() {
        let context = glib::MainContext::new();
        context
            .with_thread_default(|| {
                context.block_on(async {
                    let script = r"printf 'old-line\n%070000d\nSandbox could not open display\n' 0 >&2; exit 17";
                    let error = wait_for_windows_launcher(&[
                        OsStr::new("bash"),
                        OsStr::new("-c"),
                        OsStr::new(script),
                    ])
                    .await
                    .unwrap_err();
                    assert!(error.message().contains("17"), "{error}");
                    assert!(
                        error.message().contains("Sandbox could not open display"),
                        "{error}"
                    );
                    assert!(!error.message().contains("old-line"));
                    assert!(error.message().chars().count() < 1024);
                });
            })
            .unwrap();
    }
}
