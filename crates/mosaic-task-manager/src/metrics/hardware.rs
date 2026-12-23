use super::*;
#[path = "gpu_sensors.rs"]
mod gpu_sensors;
use nvml_wrapper::enum_wrappers::device::{Clock, TemperatureSensor};

#[path = "dimm.rs"]
mod dimm;
pub(super) fn inventory(o: &mut Telemetry) {
    dimm::inventory(o);
    if let Some(info) = read("/proc/cpuinfo") {
        let mut model = None;
        let mut cores = std::collections::BTreeSet::new();
        let mut virtualisation = None;
        for block in info.split("\n\n") {
            let fields: HashMap<_, _> = block
                .lines()
                .filter_map(|s| s.split_once(':').map(|(k, v)| (k.trim(), v.trim())))
                .collect();
            model = model.or_else(|| {
                fields
                    .get("model name")
                    .or_else(|| fields.get("Hardware"))
                    .copied()
            });
            if let Some((socket, core)) = fields.get("physical id").zip(fields.get("core id")) {
                cores.insert((*socket, *core));
            }
            if let Some(flags) = fields.get("flags") {
                virtualisation = Some(flags.split_whitespace().any(|f| f == "vmx" || f == "svm"));
            }
        }
        if let Some(m) = model {
            o.detail("cpu", "Model", m)
        }
        if !cores.is_empty() {
            o.detail("cpu", "Physical cores", cores.len().to_string())
        }
        if let Some(v) = virtualisation {
            o.detail(
                "cpu",
                "Virtualization CPU flag",
                if v { "Present" } else { "Not exposed" },
            )
        }
    }
    if let Some(s) = read("/sys/devices/system/cpu/online") {
        o.detail("cpu", "Online CPUs", s)
    }
    for sub in entries("/sys/devices/system/cpu/cpu0/cache") {
        if let (Some(level), Some(kind), Some(size)) = (
            read(sub.join("level")),
            read(sub.join("type")),
            read(sub.join("size")),
        ) {
            o.detail("cpu", format!("CPU0 L{level} {kind}"), size);
        }
    }
    for (field, l) in [
        ("scaling_driver", "Frequency driver"),
        ("scaling_governor", "Frequency governor"),
        ("base_frequency", "Base frequency (kHz)"),
        ("cpuinfo_max_freq", "Maximum frequency (kHz)"),
    ] {
        if let Some(v) = read(Path::new("/sys/devices/system/cpu/cpu0/cpufreq").join(field)) {
            o.detail("cpu", l, v)
        }
    }
    if let Some(u) = read("/proc/sys/kernel/osrelease") {
        o.detail("system", "Linux kernel", u)
    }
    if let Some(v) = read("/etc/os-release").and_then(|s| {
        s.lines()
            .find_map(|l| l.strip_prefix("PRETTY_NAME="))
            .map(|v| v.trim_matches('"').to_owned())
    }) {
        o.detail("system", "Operating system", v)
    }
    for (attr, l) in [("sys_vendor", "System vendor"), ("product_name", "Product")] {
        if let Some(v) = read(Path::new("/sys/class/dmi/id").join(attr)) {
            o.detail("system", l, v)
        }
    }
    o.detail("system", "Architecture", std::env::consts::ARCH);
    for card in entries("/sys/class/drm") {
        let id = name(&card);
        if !id
            .strip_prefix("card")
            .is_some_and(|s| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()))
        {
            continue;
        }
        let d = card.join("device");
        let v = read(d.join("vendor"));
        let vendor = match v.as_deref() {
            Some("0x10de") => "NVIDIA",
            Some("0x1002") => "AMD",
            Some("0x8086") => "Intel",
            Some(s) => s,
            None => continue,
        };
        let device = read(d.join("device")).unwrap_or_default();
        let driver = fs::read_link(d.join("driver"))
            .ok()
            .map(|p| name(&p))
            .unwrap_or_default();
        if let Some(model) = read(d.join("product_name")) {
            o.detail("gpu", format!("{id} product"), model);
        }
        if !driver.is_empty()
            && let Some(v) = read(Path::new("/sys/module").join(&driver).join("version"))
        {
            o.detail("gpu", format!("{id} {driver} driver version"), v);
        }
        o.detail(
            "gpu",
            id,
            format!("{vendor} {device} {driver}").trim().to_owned(),
        );
    }
}
fn nvml(o: &mut Telemetry, n: &Nvml) {
    if let Ok(driver) = n.sys_driver_version() {
        o.detail("gpu", "NVIDIA driver", driver)
    }
    for i in 0..n.device_count().unwrap_or(0) {
        let Ok(d) = n.device_by_index(i) else {
            continue;
        };
        let name = d.name().unwrap_or_else(|_| format!("NVIDIA {i}"));
        let prefix = format!("gpu:{}", d.uuid().unwrap_or_else(|_| format!("nvidia{i}")));
        o.detail("gpu", format!("GPU {i}"), &name);
        if let Ok(p) = d.pci_info() {
            o.detail("gpu", format!("{name} PCI"), p.bus_id);
        }
        let mut add = |id: &str, l: &str, unit: &'static str, v: Option<f64>| {
            if let Some(v) = v {
                o.gauge(
                    format!("{prefix}:{id}"),
                    format!("{name} {l}"),
                    unit,
                    Some(v),
                )
            }
        };
        add(
            "busy",
            "GPU",
            "%",
            d.utilization_rates().ok().map(|v| f64::from(v.gpu)),
        );
        add(
            "decode",
            "Video decode",
            "%",
            d.decoder_utilization()
                .ok()
                .map(|v| f64::from(v.utilization)),
        );
        add(
            "encode",
            "Video encode",
            "%",
            d.encoder_utilization()
                .ok()
                .map(|v| f64::from(v.utilization)),
        );
        let mem = d.memory_info().ok();
        add("vram", "VRAM", "B", mem.as_ref().map(|m| m.used as f64));
        add(
            "temp",
            "Temperature",
            "°C",
            d.temperature(TemperatureSensor::Gpu).ok().map(f64::from),
        );
        add(
            "power",
            "Power",
            "W",
            d.power_usage().ok().map(|x| f64::from(x) / 1000.),
        );
        add("fan", "Fan", "%", d.fan_speed(0).ok().map(f64::from));
        for (kind, id, l) in [
            (Clock::Graphics, "frequency", "Graphics clock"),
            (Clock::Memory, "mem_freq", "Memory clock"),
        ] {
            add(
                id,
                l,
                "Hz",
                d.clock_info(kind).ok().map(|x| f64::from(x) * 1e6),
            )
        }
        if let Some(m) = mem {
            o.detail("gpu", format!("{name} VRAM total"), bytes(m.total))
        }
    }
}
pub(super) fn sample(o: &mut Telemetry, n: Option<&Nvml>) {
    if let Some(v) = number("/sys/devices/system/cpu/cpu0/cpufreq/scaling_cur_freq") {
        o.gauge(
            "cpu:frequency",
            "CPU0 current frequency",
            "Hz",
            Some(v as f64 * 1000.),
        )
    }
    if let Some(up) =
        read("/proc/uptime").and_then(|s| s.split_whitespace().next()?.parse::<f64>().ok())
    {
        o.detail(
            "system",
            "Uptime",
            format!(
                "{} d {:02} h {:02} m",
                up as u64 / 86400,
                up as u64 / 3600 % 24,
                up as u64 / 60 % 60
            ),
        )
    }
    for zone in entries("/sys/class/thermal") {
        let z = name(&zone);
        if !z.starts_with("thermal_zone") {
            continue;
        }
        if let Some(t) = read(zone.join("temp")).and_then(|s| s.parse::<i64>().ok()) {
            let label = read(zone.join("type")).unwrap_or_else(|| z.clone());
            o.gauge(
                format!("power:temp:{z}"),
                label,
                "°C",
                Some(t as f64 / 1000.),
            );
        }
    }
    for hw in entries("/sys/class/hwmon") {
        let chip = read(hw.join("name")).unwrap_or_else(|| name(&hw));
        let id = name(&hw);
        for sensor in entries(&hw) {
            let file = name(&sensor);
            if let Some((tag, unit, scale)) = gpu_sensors::channel(&chip, &file)
                && let Some(v) = read(&sensor).and_then(|s| s.parse::<i64>().ok())
            {
                o.gauge(
                    format!("gpu:{chip}:{id}:{file}"),
                    format!("{chip} {id} {tag}"),
                    unit,
                    Some(v as f64 / scale),
                );
            }
            let Some(index) = file
                .strip_prefix("temp")
                .and_then(|v| v.strip_suffix("_input"))
            else {
                continue;
            };
            if index.is_empty() || !index.bytes().all(|b| b.is_ascii_digit()) {
                continue;
            }
            let tag = format!("temp{index}");
            let Some(raw) = read(&sensor).and_then(|v| v.parse::<i64>().ok()) else {
                continue;
            };
            let label =
                read(hw.join(format!("{tag}_label"))).unwrap_or_else(|| format!("{chip} {tag}"));
            o.gauge(
                format!("power:hwmon:{chip}:{id}:{tag}"),
                label.clone(),
                "°C",
                Some(raw as f64 / 1000.),
            );
            if let Some(alarm) = number(hw.join(format!("{tag}_crit_alarm"))).filter(|v| *v != 0) {
                let section = if chip.starts_with("nvme") || chip == "drivetemp" {
                    "storage"
                } else {
                    "power"
                };
                o.detail(
                    section,
                    format!("{label} critical sensor alarm"),
                    alarm.to_string(),
                );
            }
        }
    }
    for supply in entries("/sys/class/power_supply") {
        let id = name(&supply);
        if let Some(t) = read(supply.join("type")) {
            o.detail(
                "power",
                format!("{id} {t}"),
                read(supply.join("status"))
                    .or_else(|| read(supply.join("online")))
                    .unwrap_or_default(),
            )
        }
        let measured = number(supply.join("power_now"))
            .map(|v| v as f64 / 1e6)
            .or_else(|| {
                Some(
                    number(supply.join("current_now"))? as f64
                        * number(supply.join("voltage_now"))? as f64
                        / 1e12,
                )
            });
        if let Some(w) = measured {
            o.gauge(
                format!("power:{id}:draw"),
                format!("{id} power"),
                "W",
                Some(w),
            )
        }
        if let Some(v) = number(supply.join("capacity")) {
            o.gauge(
                format!("power:{id}:charge"),
                format!("{id} charge"),
                "%",
                Some(v as f64),
            )
        }
    }
    if let Some(n) = n {
        nvml(o, n)
    }
    for card in entries("/sys/class/drm") {
        let id = name(&card);
        if !id
            .strip_prefix("card")
            .is_some_and(|s| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()))
        {
            continue;
        }
        let d = card.join("device");
        for (file, label, unit) in [
            ("gpu_busy_percent", "GPU busy", "%"),
            ("mem_info_vram_used", "VRAM", "B"),
            ("mem_info_gtt_used", "GTT", "B"),
        ] {
            if let Some(v) = number(d.join(file)) {
                o.gauge(
                    format!("gpu:{id}:{file}"),
                    format!("{id} {label}"),
                    unit,
                    Some(v as f64),
                )
            }
        }
        if let Some(v) = number(d.join("mem_info_vram_total")) {
            o.detail("gpu", format!("{id} VRAM total"), bytes(v))
        }
        if let Some(f) = number(card.join("gt_cur_freq_mhz")) {
            o.gauge(
                format!("gpu:{id}:frequency"),
                format!("{id} graphics clock"),
                "Hz",
                Some(f as f64 * 1e6),
            )
        }
    }
}
