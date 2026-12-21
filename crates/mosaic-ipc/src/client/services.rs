use std::error::Error;
use zbus::blocking::Connection;

pub(super) fn handle(connection: &Connection, args: &[String]) -> Result<bool, Box<dyn Error>> {
    match args {
        [domain, status]
            if matches!(
                domain.as_str(),
                "wifi" | "bluetooth" | "brightness" | "power"
            ) && status == "status" =>
        {
            let proxy = zbus::blocking::Proxy::new(
                connection,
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
            return Ok(true);
        }
        [domain, action, owner, expected, target] if domain == "power" && action == "set" => {
            let proxy = zbus::blocking::Proxy::new(
                connection,
                crate::SERVICES_BUS,
                crate::SERVICES_PATH,
                crate::SERVICES_BUS,
            )?;
            proxy.call::<_, _, ()>("SetPowerProfile", &(owner, expected, target))?;
            return Ok(true);
        }
        [wifi, scan, adapter] if wifi == "wifi" && scan == "scan" => {
            let proxy = zbus::blocking::Proxy::new(
                connection,
                crate::SERVICES_BUS,
                crate::SERVICES_PATH,
                crate::SERVICES_BUS,
            )?;
            proxy.call::<_, _, ()>("ScanWifi", &(adapter,))?;
            return Ok(true);
        }
        [wifi, connect, adapter, protection, ssid] if wifi == "wifi" && connect == "connect" => {
            let secured = match protection.as_str() {
                "open" => false,
                "secured" => true,
                _ => return Err("use open or secured".into()),
            };
            let proxy = zbus::blocking::Proxy::new(
                connection,
                crate::SERVICES_BUS,
                crate::SERVICES_PATH,
                crate::SERVICES_BUS,
            )?;
            let active: String = proxy.call("ConnectWifi", &(adapter, ssid.as_bytes(), secured))?;
            println!("{active}");
            return Ok(true);
        }
        [wifi, disconnect, adapter, active] if wifi == "wifi" && disconnect == "disconnect" => {
            let proxy = zbus::blocking::Proxy::new(
                connection,
                crate::SERVICES_BUS,
                crate::SERVICES_PATH,
                crate::SERVICES_BUS,
            )?;
            proxy.call::<_, _, ()>("DisconnectWifi", &(adapter, active))?;
            return Ok(true);
        }
        _ => (),
    }
    if args.first().is_some_and(|command| command == "audio") {
        let proxy = zbus::blocking::Proxy::new(
            connection,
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
        return Ok(true);
    }
    Ok(false)
}
