use std::collections::HashSet;

#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub enum Capture {
    Monitor(String),
    Window(String),
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Source {
    pub capture: Capture,
    pub title: String,
    pub detail: String,
    pub response: String,
}

pub fn parse_sources(input: &str) -> Vec<Source> {
    let mut identities = HashSet::new();
    input
        .split_terminator('\n')
        .filter_map(parse_source)
        .filter(|source| identities.insert(source.capture.clone()))
        .take(128)
        .collect()
}

fn parse_source(line: &str) -> Option<Source> {
    if line.contains('\0') || line.len() > 8192 {
        return None;
    }
    let (capture, title, detail) = if let Some(output) = line.strip_prefix("Monitor: ") {
        let (name, description) = output.split_once(' ').unwrap_or((output, ""));
        (
            Capture::Monitor(valid_identity(name)?),
            name.to_owned(),
            description.trim().to_owned(),
        )
    } else {
        let window = line.strip_prefix("Window: ")?.strip_suffix(')')?;
        let (title, identifier) = window.rsplit_once(" (")?;
        (
            Capture::Window(valid_identity(identifier)?),
            title.trim().to_owned(),
            String::new(),
        )
    };
    Some(Source {
        capture,
        title,
        detail,
        response: line.to_owned(),
    })
}

fn valid_identity(identity: &str) -> Option<String> {
    (!identity.is_empty()
        && identity.len() <= 256
        && !identity
            .chars()
            .any(|c| c.is_whitespace() || c.is_control()))
    .then(|| identity.to_owned())
}
