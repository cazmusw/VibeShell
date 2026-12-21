use super::{AudioError, AudioState, Device, NORMAL_VOLUME};

pub(super) fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 255
        && !name.starts_with('-')
        && name
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"_.-".contains(&c))
}

pub(super) fn valid_action(action: &str, device: &str, value: u32) -> bool {
    let stream_index = || {
        device.len() <= 10
            && device.bytes().all(|b| b.is_ascii_digit())
            && device.parse::<u32>().is_ok()
    };
    match action {
        "sink-volume" | "source-volume" => valid_name(device) && value <= 100,
        "sink-balance" => valid_name(device) && value <= 200,
        "sink-mute" | "source-mute" => valid_name(device) && value <= 1,
        "default-sink" | "default-source" => valid_name(device) && value == 0,
        "stream-volume" => stream_index() && value <= 100,
        "stream-mute" => stream_index() && value <= 1,
        "stream-output" => valid_name(device),
        "card-profile" | "sink-port" | "source-port" => valid_name(device) && value < 64,
        _ => false,
    }
}

fn named_device<'a>(devices: &'a [Device], name: &str) -> Result<&'a Device, AudioError> {
    devices
        .iter()
        .find(|device| device.name == name)
        .ok_or_else(|| AudioError::InvalidArgument("audio device is no longer available".into()))
}

fn selection_arguments<'a>(
    state: &'a AudioState,
    action: &str,
    name: &'a str,
    index: u32,
) -> Result<Vec<&'a str>, AudioError> {
    let (command, options) = match action {
        "card-profile" => (
            "set-card-profile",
            &state
                .cards
                .iter()
                .find(|card| card.name == name)
                .ok_or_else(|| {
                    AudioError::InvalidArgument("audio card is no longer available".into())
                })?
                .profiles,
        ),
        "sink-port" => ("set-sink-port", &named_device(&state.sinks, name)?.ports),
        "source-port" => (
            "set-source-port",
            &named_device(&state.sources, name)?.ports,
        ),
        _ => {
            return Err(AudioError::InvalidArgument(
                "invalid hardware action".into(),
            ));
        }
    };
    let choice = options
        .get(index as usize)
        .filter(|choice| choice.available)
        .ok_or_else(|| {
            AudioError::InvalidArgument("audio profile or port is no longer available".into())
        })?;
    Ok(vec![command, name, &choice.name])
}

fn scaled_volume(channels: &[u32], percent: u32) -> Vec<String> {
    let absolute = percent * NORMAL_VOLUME / 100;
    let max = channels.iter().copied().max().unwrap_or(0);
    if max == 0 {
        return vec![format!("{percent}%")];
    }
    channels
        .iter()
        .map(|value| (u64::from(*value) * u64::from(absolute) / u64::from(max)).to_string())
        .collect()
}

pub(super) fn plan_action(
    state: &AudioState,
    revision: u64,
    action: &str,
    name: &str,
    value: u32,
) -> Result<Vec<String>, AudioError> {
    if !state.available {
        return Err(AudioError::Unavailable(
            "audio server is unavailable".into(),
        ));
    }
    if state.revision != revision {
        return Err(AudioError::Conflict("audio state changed".into()));
    }
    let stream = |index| {
        state
            .playback
            .iter()
            .find(|stream| stream.index == index)
            .ok_or_else(|| {
                AudioError::InvalidArgument("playback stream no longer available".into())
            })
    };
    let output = || named_device(&state.sinks, name);
    let input = || named_device(&state.sources, name);
    let volume_args;
    let stream_id;
    let mute = if value == 0 { "0" } else { "1" };
    let argv = match action {
        "card-profile" | "sink-port" | "source-port" => {
            selection_arguments(state, action, name, value)?
        }
        "sink-volume" | "source-volume" | "stream-volume" => {
            let (command, channels) = match action {
                "stream-volume" => {
                    let index = name
                        .parse()
                        .map_err(|_| AudioError::InvalidArgument("invalid stream index".into()))?;
                    ("set-sink-input-volume", stream(index)?.channels.as_slice())
                }
                "source-volume" => ("set-source-volume", input()?.channels.as_slice()),
                _ => ("set-sink-volume", output()?.channels.as_slice()),
            };
            volume_args = scaled_volume(channels, value);
            let mut argv = vec![command, name];
            argv.extend(volume_args.iter().map(String::as_str));
            argv
        }
        "sink-balance" => {
            let output = output()?;
            let channels = output
                .stereo
                .and_then(|order| order.set_balance(&output.channels, value))
                .ok_or_else(|| {
                    AudioError::InvalidArgument("active stereo volume required".into())
                })?;
            volume_args = channels
                .into_iter()
                .map(|value| value.to_string())
                .collect();
            let mut argv = vec!["set-sink-volume", name];
            argv.extend(volume_args.iter().map(String::as_str));
            argv
        }
        "stream-output" => {
            stream(value)?;
            output()?;
            stream_id = value.to_string();
            vec!["move-sink-input", &stream_id, name]
        }
        "stream-mute" => {
            let index = name
                .parse()
                .map_err(|_| AudioError::InvalidArgument("invalid stream index".into()))?;
            stream(index)?;
            vec!["set-sink-input-mute", name, mute]
        }
        "sink-mute" | "default-sink" => {
            output()?;
            if action == "sink-mute" {
                vec!["set-sink-mute", name, mute]
            } else {
                vec!["set-default-sink", name]
            }
        }
        "source-mute" | "default-source" => {
            input()?;
            if action == "source-mute" {
                vec!["set-source-mute", name, mute]
            } else {
                vec!["set-default-source", name]
            }
        }
        _ => return Err(AudioError::InvalidArgument("unknown audio action".into())),
    };
    Ok(argv.into_iter().map(str::to_owned).collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audio::parse_snapshot;

    fn state() -> AudioState {
        let mut state = parse_snapshot(
            r#"{"default_sink_name":"speakers"}"#,
            r#"[{"name":"speakers","channel_map":"front-right,front-left","mute":false,
                  "volume":{"front-right":{"value":32768},"front-left":{"value":65536}},
                  "ports":[{"name":"speaker","availability":"not available"},{"name":"headset"}]}]"#,
            "[]",
            "[]",
            "[]",
        )
        .unwrap();
        state.revision = 42;
        state
    }

    #[test]
    fn left_right_argv_preserves_hardware_channel_order() {
        let state = state();
        assert_eq!(
            plan_action(&state, 42, "sink-volume", "speakers", 50).unwrap(),
            ["set-sink-volume", "speakers", "16384", "32768"]
        );
        assert_eq!(
            plan_action(&state, 42, "sink-balance", "speakers", 0).unwrap(),
            ["set-sink-volume", "speakers", "0", "65536"]
        );
    }

    #[test]
    fn unavailable_choices_and_stale_revisions_never_produce_a_command() {
        let state = state();
        assert!(matches!(
            plan_action(&state, 41, "sink-volume", "speakers", 50),
            Err(AudioError::Conflict(_))
        ));
        assert!(matches!(
            plan_action(&state, 42, "sink-port", "speakers", 1),
            Err(AudioError::InvalidArgument(_))
        ));
        assert_eq!(
            plan_action(&state, 42, "sink-port", "speakers", 0).unwrap(),
            ["set-sink-port", "speakers", "headset"]
        );
    }
}
