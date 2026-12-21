use std::error::Error;
use zbus::blocking::{Connection, Proxy};

// DBusMenu timestamps are monotonic milliseconds modulo 2^32, not Unix time.
fn event_timestamp() -> u32 {
    let now = rustix::time::clock_gettime(rustix::time::ClockId::Monotonic);
    (now.tv_sec as u32)
        .wrapping_mul(1000)
        .wrapping_add((now.tv_nsec / 1_000_000) as u32)
}

pub(super) fn handle(
    connection: &Connection,
    shell: &Proxy<'_>,
    args: &[&str],
) -> Result<bool, Box<dyn Error>> {
    match args {
        ["tray", "state"] => {
            let text: String = shell.call("GetTrayState", &())?;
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
                connection,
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
                connection,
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
                connection,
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
        _ => return Ok(false),
    }
    Ok(true)
}
