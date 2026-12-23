//! Known standardized hwmon input channels; never label a PWM setting as speed.
pub(super) fn channel(chip: &str, file: &str) -> Option<(String, &'static str, f64)> {
    if !matches!(chip, "amdgpu" | "xe" | "i915" | "nouveau" | "nvidia") {
        return None;
    }
    let numbered = |prefix: &str, suffix: &str| {
        let n = file.strip_prefix(prefix)?.strip_suffix(suffix)?;
        (!n.is_empty() && n.bytes().all(|c| c.is_ascii_digit())).then_some(n.to_owned())
    };
    if let Some(n) = numbered("fan", "_input") {
        return Some((format!("fan {n}"), "RPM", 1.));
    }
    if let Some(n) = numbered("power", "_average") {
        return Some((format!("reported domain {n} average power"), "W", 1e6));
    }
    if let Some(n) = numbered("power", "_input") {
        return Some((format!("reported domain {n} power"), "W", 1e6));
    }
    if let Some(n) = numbered("temp", "_input") {
        return Some((format!("temperature {n}"), "°C", 1e3));
    }
    // The amdgpu ABI identifies these two domains explicitly. Other drivers' labels vary.
    if chip == "amdgpu" {
        match file {
            "freq1_input" => return Some(("graphics clock".into(), "Hz", 1.)),
            "freq2_input" => return Some(("memory clock".into(), "Hz", 1.)),
            _ => {}
        }
    }
    None
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn sensor_units_do_not_alias_fan_controls_or_other_domains() {
        assert!(channel("nvme", "temp1_input").is_none());
        assert!(channel("amdgpu", "pwm1").is_none());
        assert!(channel("i915", "freq2_input").is_none());
        assert_eq!(channel("amdgpu", "freq2_input").unwrap().1, "Hz");
        assert_eq!(channel("xe", "fan1_input").unwrap().1, "RPM");
        assert_eq!(channel("amdgpu", "power1_average").unwrap().2, 1e6);
    }
}
