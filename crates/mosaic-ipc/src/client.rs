use crate::{DialogInfo, DockInfo, OutputInfo};
use std::time::Duration;

#[derive(serde::Serialize)]
struct OutputSnapshot {
    outputs: Vec<OutputInfo>,
}

// DBusMenu timestamps are monotonic milliseconds modulo 2^32, not Unix time.
fn event_timestamp() -> u32 {
    let now = rustix::time::clock_gettime(rustix::time::ClockId::Monotonic);
    (now.tv_sec as u32)
        .wrapping_mul(1000)
        .wrapping_add((now.tv_nsec / 1_000_000) as u32)
}

pub fn cli(args: &[String]) -> Result<(), Box<dyn std::error::Error>> {
    let connection = zbus::blocking::connection::Builder::session()?
        .method_timeout(Duration::from_secs(5))
        .build()?;
    match args {
        [domain, status]
            if matches!(
                domain.as_str(),
                "wifi" | "bluetooth" | "brightness" | "power"
            ) && status == "status" =>
        {
            let proxy = zbus::blocking::Proxy::new(
                &connection,
                crate::SERVICES_BUS,
                crate::SERVICES_PATH,
                crate::SERVICES_BUS,
            )?;
            let method = match domain.as_str() {
                "wifi" => "GetWifi",
                "bluetooth" => "GetBluetooth",
                "power" => "GetPower",
                _ => "GetBrightness",
            };
            let text: String = proxy.call(method, &())?;
            print!("{text}");
            return Ok(());
        }
        [domain, action, owner, expected, target] if domain == "power" && action == "set" => {
            let proxy = zbus::blocking::Proxy::new(
                &connection,
                crate::SERVICES_BUS,
                crate::SERVICES_PATH,
                crate::SERVICES_BUS,
            )?;
            proxy.call::<_, _, ()>("SetPowerProfile", &(owner, expected, target))?;
            return Ok(());
        }
        [wifi, scan, adapter] if wifi == "wifi" && scan == "scan" => {
            let proxy = zbus::blocking::Proxy::new(
                &connection,
                crate::SERVICES_BUS,
                crate::SERVICES_PATH,
                crate::SERVICES_BUS,
            )?;
            proxy.call::<_, _, ()>("ScanWifi", &(adapter,))?;
            return Ok(());
        }
        [wifi, connect, adapter, protection, ssid] if wifi == "wifi" && connect == "connect" => {
            let secured = match protection.as_str() {
                "open" => false,
                "secured" => true,
                _ => return Err("use open or secured".into()),
            };
            let proxy = zbus::blocking::Proxy::new(
                &connection,
                crate::SERVICES_BUS,
                crate::SERVICES_PATH,
                crate::SERVICES_BUS,
            )?;
            let active: String = proxy.call("ConnectWifi", &(adapter, ssid.as_bytes(), secured))?;
            println!("{active}");
            return Ok(());
        }
        [wifi, disconnect, adapter, active] if wifi == "wifi" && disconnect == "disconnect" => {
            let proxy = zbus::blocking::Proxy::new(
                &connection,
                crate::SERVICES_BUS,
                crate::SERVICES_PATH,
                crate::SERVICES_BUS,
            )?;
            proxy.call::<_, _, ()>("DisconnectWifi", &(adapter, active))?;
            return Ok(());
        }
        _ => (),
    }
    if args.first().is_some_and(|command| command == "audio") {
        let proxy = zbus::blocking::Proxy::new(
            &connection,
            crate::SERVICES_BUS,
            crate::SERVICES_PATH,
            crate::SERVICES_BUS,
        )?;
        match args {
            [_, status] if status == "status" => {
                let output: String = proxy.call("GetAudio", &())?;
                print!("{output}");
            }
            [_, set, revision, action, device, value] if set == "set" => {
                proxy.call::<_, _, ()>(
                    "SetAudio",
                    &(
                        revision.parse::<u64>()?,
                        action,
                        device,
                        value.parse::<u32>()?,
                    ),
                )?;
            }
            _ => return Err("invalid audio command".into()),
        }
        return Ok(());
    }
    let proxy = zbus::blocking::Proxy::new(
        &connection,
        crate::SHELL_BUS,
        crate::SHELL_PATH,
        crate::SHELL_BUS,
    )?;
    match args
        .iter()
        .map(String::as_str)
        .collect::<Vec<_>>()
        .as_slice()
    {
        ["tray", "state"] => {
            let text: String = proxy.call("GetTrayState", &())?;
            print!("{text}");
        }
        ["tray", "menu", key] => {
            #[derive(serde::Serialize)]
            struct Reply {
                available: bool,
                token: u64,
                revision: u32,
                rows: Vec<mosaic_core::menu::MenuRow>,
            }
            let tray = zbus::blocking::Proxy::new(
                &connection,
                crate::TRAY_BUS,
                crate::TRAY_PATH,
                crate::TRAY_BUS,
            )?;
            let (available, token, revision, rows): (
                bool,
                u64,
                u32,
                Vec<mosaic_core::menu::RowWire>,
            ) = tray.call("GetMenu", &(key, 0i32, true))?;
            print!(
                "{}",
                toml::to_string(&Reply {
                    available,
                    token,
                    revision,
                    rows: rows
                        .into_iter()
                        .map(mosaic_core::menu::MenuRow::from_wire)
                        .collect()
                })?
            );
        }
        ["tray", "menu-event", key, token, id] => {
            let tray = zbus::blocking::Proxy::new(
                &connection,
                crate::TRAY_BUS,
                crate::TRAY_PATH,
                crate::TRAY_BUS,
            )?;
            tray.call::<_, _, ()>(
                "MenuEvent",
                &(
                    key,
                    token.parse::<u64>()?,
                    id.parse::<i32>()?,
                    "clicked",
                    event_timestamp(),
                ),
            )?;
        }
        ["tray", "snapshot"] => {
            #[derive(serde::Serialize)]
            struct Snapshot {
                revision: u64,
                items: Vec<mosaic_core::tray_model::TrayItem>,
            }
            let tray = zbus::blocking::Proxy::new(
                &connection,
                crate::TRAY_BUS,
                crate::TRAY_PATH,
                crate::TRAY_BUS,
            )?;
            let (revision, items): (u64, Vec<mosaic_core::tray_model::Wire>) =
                tray.call("GetSnapshot", &())?;
            print!(
                "{}",
                toml::to_string(&Snapshot {
                    revision,
                    items: items
                        .into_iter()
                        .map(mosaic_core::tray_model::TrayItem::from_wire)
                        .collect()
                })?
            );
        }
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
