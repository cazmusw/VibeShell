mod services;
mod tray_commands;

use crate::{DialogInfo, DockInfo, OutputInfo};
use std::time::Duration;

#[derive(serde::Serialize)]
struct OutputSnapshot {
    outputs: Vec<OutputInfo>,
}

pub fn cli(args: &[String]) -> Result<(), Box<dyn std::error::Error>> {
    let connection = zbus::blocking::connection::Builder::session()?
        .method_timeout(Duration::from_secs(5))
        .build()?;
    if services::handle(&connection, args)? {
        return Ok(());
    }
    let proxy = zbus::blocking::Proxy::new(
        &connection,
        crate::SHELL_BUS,
        crate::SHELL_PATH,
        crate::SHELL_BUS,
    )?;
    let args: Vec<_> = args.iter().map(String::as_str).collect();
    if tray_commands::handle(&connection, &proxy, &args)? {
        return Ok(());
    }
    match args.as_slice() {
        ["outputs"] => {
            let outputs: Vec<OutputInfo> = proxy.call("GetOutputs", &())?;
            print!("{}", toml::to_string(&OutputSnapshot { outputs })?);
        }
        ["window-outputs"] => {
            let windows: Vec<(u64, u32, Vec<String>)> = proxy.call("GetWindowOutputs", &())?;
            for (epoch, id, names) in windows {
                print!("{epoch}\t{id}");
                for name in names {
                    print!("\t{name}");
                }
                println!();
            }
        }
        ["launcher", hint @ ..] => {
            proxy.call::<_, _, ()>("ShowLauncher", &(hint.first().copied().unwrap_or(""),))?
        }
        ["applications", hint @ ..] => {
            proxy.call::<_, _, ()>("ShowApplications", &(hint.first().copied().unwrap_or(""),))?
        }
        ["settings"] => proxy.call::<_, _, ()>("OpenSettings", &("",))?,
        ["settings", page] => proxy.call::<_, _, ()>("OpenSettings", &(*page,))?,
        ["wifi", "show", hint @ ..] if hint.len() <= 1 => {
            proxy.call::<_, _, ()>("ShowWifi", &(hint.first().copied().unwrap_or(""),))?
        }
        ["bluetooth", "show", hint @ ..] if hint.len() <= 1 => {
            proxy.call::<_, _, ()>("ShowBluetooth", &(hint.first().copied().unwrap_or(""),))?
        }
        ["brightness", "show", hint @ ..] if hint.len() <= 1 => {
            proxy.call::<_, _, ()>("ShowBrightness", &(hint.first().copied().unwrap_or(""),))?
        }
        ["temperatures", "show", hint @ ..] if hint.len() <= 1 => {
            proxy.call::<_, _, ()>("ShowTemperatures", &(hint.first().copied().unwrap_or(""),))?
        }
        ["power", "show", hint @ ..] if hint.len() <= 1 => {
            proxy.call::<_, _, ()>("ShowPower", &(hint.first().copied().unwrap_or(""),))?
        }
        ["notifications", args @ ..] if matches!(args, [] | ["show"] | ["show", _]) => {
            proxy.call::<_, _, ()>("ShowNotifications", &(args.get(1).copied().unwrap_or(""),))?
        }
        ["control-center", hint @ ..] if hint.len() <= 1 => proxy.call::<_, _, ()>(
            "ToggleControlCenter",
            &(hint.first().copied().unwrap_or(""),),
        )?,
        ["trash", "status"] => {
            let state: String = proxy.call("GetTrashStatus", &())?;
            println!("{state}");
        }
        ["dialog", "state"] => {
            let state: DialogInfo = proxy.call("GetDialogState", &())?;
            print!("{}", toml::to_string(&state)?);
        }
        ["dialog", "close"] => proxy.call::<_, _, ()>("CloseDialog", &())?,
        ["dock", "show", hint @ ..] => {
            proxy.call::<_, _, ()>("ShowDock", &(hint.first().copied().unwrap_or(""),))?
        }
        ["dock", "cards"] => {
            let ids: Vec<u32> = proxy.call("GetDockCards", &())?;
            for id in ids {
                println!("{id}");
            }
        }
        ["dock", "cards", output] => {
            let ids: Vec<u32> = proxy.call("GetDockCardsForOutput", &(*output,))?;
            for id in ids {
                println!("{id}");
            }
        }
        ["dock", "state"] => {
            let info: DockInfo = proxy.call("GetDockState", &())?;
            print!("{}", toml::to_string(&info)?);
        }
        ["dock", "state", output] => {
            let info: DockInfo = proxy.call("GetDockStateForOutput", &(*output,))?;
            print!("{}", toml::to_string(&info)?);
        }
        ["wallpaper", "stats"] => {
            let text: String = proxy.call("GetWallpaperRuntime", &())?;
            print!("{text}");
        }
        ["config", "recover"] => {
            let (_, text): (u64, String) = proxy.call("RecoverConfig", &())?;
            print!("{text}");
        }
        ["config", op @ ("import" | "reset"), input] => {
            use std::io::Read;
            let (revision, _): (u64, String) = proxy.call("GetConfig", &())?;
            let result: (u64, String) = if *op == "reset" {
                proxy.call("ResetConfig", &(revision, input))?
            } else {
                let mut text = String::new();
                let file = std::fs::File::open(input)?;
                if !file.metadata()?.is_file() {
                    return Err("expected a regular configuration file".into());
                }
                file.take(65_537).read_to_string(&mut text)?;
                if text.len() > 65_536 {
                    return Err("configuration exceeds 64 KiB".into());
                }
                proxy.call("ReplaceConfig", &(revision, text))?
            };
            print!("{}", result.1);
        }
        ["config", "get"] => {
            let (_, text): (u64, String) = proxy.call("GetConfig", &())?;
            print!("{text}");
        }
        ["config", "set", patch] => {
            let (revision, _): (u64, String) = proxy.call("GetConfig", &())?;
            let (_, text): (u64, String) = proxy.call("ApplyPatch", &(revision, patch))?;
            print!("{text}");
        }
        ["reorder", source, before] => {
            let (revision, _): (u64, String) = proxy.call("GetConfig", &())?;
            let (_, text): (u64, String) = proxy.call("ReorderPin", &(revision, source, before))?;
            print!("{text}");
        }
        ["reload"] => proxy.call::<_, _, ()>("Reload", &())?,
        ["quit"] => proxy.call::<_, _, ()>("Quit", &())?,
        ["launch", id] => proxy.call::<_, _, ()>("Launch", &(id,))?,
        ["pin", id] => proxy.call::<_, _, ()>("Pin", &(id, true))?,
        ["unpin", id] => proxy.call::<_, _, ()>("Pin", &(id, false))?,
        ["windows"] => {
            let windows: Vec<(u64, u32, String, bool, bool)> = proxy.call("GetWindows", &())?;
            for (epoch, id, app, active, minimized) in windows {
                println!("{epoch}\t{id}\t{app:?}\t{active}\t{minimized}");
            }
        }
        ["window", action, epoch, id] => proxy.call::<_, _, ()>(
            "RequestWindow",
            &(epoch.parse::<u64>()?, id.parse::<u32>()?, action),
        )?,
        _ => return Err("invalid command".into()),
    }
    Ok(())
}
