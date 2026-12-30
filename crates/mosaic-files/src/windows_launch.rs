use crate::files_locale::tr;
use gtk::{gio, glib, prelude::*};
use std::{
    cell::RefCell,
    path::{Path, PathBuf},
    rc::Rc,
    time::Duration,
};

pub fn executable(file: &gio::File) -> Option<PathBuf> {
    file.path().filter(|path| {
        path.extension().is_some_and(|ext| {
            ["exe", "msi", "msp", "lnk", "reg", "bat", "cmd"]
                .iter()
                .any(|kind| ext.eq_ignore_ascii_case(kind))
        })
    })
}

pub async fn launch(path: &Path, parent: glib::WeakRef<gtk::Window>) -> Result<(), glib::Error> {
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
    let path = path.to_owned();
    let resolved = gio::spawn_blocking(move || path.canonicalize())
        .await
        .ok()
        .and_then(Result::ok)
        .ok_or_else(|| {
            glib::Error::new(
                gio::IOErrorEnum::NotFound,
                tr("Выберите доступный для чтения локальный файл .exe."),
            )
        })?;
    // An older NixOS generation only knows the EXE protocol. Never send other file
    // types through it or silently run an installer after the user cancels.
    let frontend = [
        "/nix/var/nix/profiles/system/sw/bin/mosaic-windows",
        "/run/current-system/sw/bin/mosaic-windows",
        "mosaic-windows",
    ]
    .into_iter()
    .find_map(glib::find_program_in_path);
    let managed = [
        "/nix/var/nix/profiles/system/sw/bin/mosaic-windows-service-v1",
        "/run/current-system/sw/bin/mosaic-windows-service-v1",
        "mosaic-windows-service-v1",
    ]
    .into_iter()
    .any(|p| glib::find_program_in_path(p).is_some());
    if let Some(frontend) = frontend.filter(|_| managed) {
        let lang = match crate::files_locale::current() {
            crate::files_locale::Language::English => "--en",
            crate::files_locale::Language::Russian => "--ru",
        };
        return wait_for_windows_launcher(&[
            frontend.as_os_str(),
            std::ffi::OsStr::new(lang),
            std::ffi::OsStr::new("--"),
            resolved.as_os_str(),
        ])
        .await;
    }
    if !resolved
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("exe"))
    {
        return Err(glib::Error::new(
            gio::IOErrorEnum::NotSupported,
            if crate::files_locale::current() == crate::files_locale::Language::English {
                "Install matching Mosaic Windows and NixOS runtime packages."
            } else {
                "Установите совместимые пакеты Mosaic Windows и NixOS runtime."
            },
        ));
    }
    // The prepared generation must win over the old session's inherited PATH.
    let runner = [
        "/nix/var/nix/profiles/system/sw/bin/mosaic-umu-run",
        "/run/current-system/sw/bin/mosaic-umu-run",
        "mosaic-umu-run",
    ]
    .into_iter()
    .find_map(glib::find_program_in_path)
    .ok_or_else(|| {
        glib::Error::new(
            gio::IOErrorEnum::NotFound,
            tr("Установите запуск Windows-приложений через Proton из NIXOS-CONFIG."),
        )
    })?;
    let args = [
        runner.as_os_str(),
        std::ffi::OsStr::new("--"),
        resolved.as_os_str(),
    ];
    let result = wait_for_windows_launcher(&args).await;
    if !result
        .as_ref()
        .is_err_and(|error| error.matches(gio::IOErrorEnum::Busy))
    {
        return result;
    }
    let Some(parent) = parent.upgrade() else {
        return result;
    };
    let dialog = gtk::AlertDialog::builder()
        .message(tr("Windows-приложение уже запущено"))
        .detail(tr(
            "Оно может работать в фоне. Перезапуск завершит только это приложение.",
        ))
        .buttons([tr("Отмена"), tr("Перезапустить")])
        .cancel_button(0)
        .default_button(0)
        .modal(true)
        .build();
    if dialog.choose_future(Some(&parent)).await != Ok(1) {
        return Ok(());
    }
    drop(parent);
    wait_for_windows_launcher(&[args[0], std::ffi::OsStr::new("--restart"), args[1], args[2]]).await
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
        if process.has_exited()
            && process.exit_status() == 75
            && output
                .lines()
                .any(|line| line == "mosaic-umu-run: This Windows application is already running")
        {
            return glib::Error::new(
                gio::IOErrorEnum::Busy,
                tr("Windows-приложение уже запущено"),
            );
        }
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

    #[test]
    fn only_a_duplicate_from_the_launcher_is_reported_as_busy() {
        let context = glib::MainContext::new();
        context
            .with_thread_default(|| {
                context.block_on(async {
                    for (script, busy) in [
                        ("echo 'mosaic-umu-run: This Windows application is already running' >&2; exit 75", true),
                        ("echo 'Application failed' >&2; exit 75", false),
                    ] {
                        let error = wait_for_windows_launcher(&[
                            OsStr::new("bash"),
                            OsStr::new("-c"),
                            OsStr::new(script),
                        ])
                        .await
                        .unwrap_err();
                        assert_eq!(error.matches(gio::IOErrorEnum::Busy), busy);
                    }
                });
            })
            .unwrap();
    }
}
