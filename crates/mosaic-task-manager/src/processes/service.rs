//! Map a currently selected process to its own host manager, never to a same-named foreign service.
use super::{Identity, Process, ProcessFiles};
use crate::metrics::catalog;
use std::io;

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ServiceRef {
    pub system: bool,
    pub unit: String,
}
fn unified(text: &str) -> Option<&str> {
    text.lines().find_map(|s| s.strip_prefix("0::"))
}
pub(super) fn from_cgroup(raw: &str, owner: u32) -> Option<ServiceRef> {
    parse_service(unified(raw)?, owner)
}
fn parse_service(path: &str, owner: u32) -> Option<ServiceRef> {
    if !path.starts_with('/') || path.contains("//") {
        return None;
    }
    let parts: Vec<_> = path.trim_start_matches('/').split('/').collect();
    if parts.len() < 2
        || parts
            .iter()
            .any(|c| c.is_empty() || *c == ".." || *c == "." || c.ends_with(".scope"))
    {
        return None;
    }
    let (system, rest) = if parts.first() == Some(&"user.slice") {
        if parts.len() < 4
            || parts[1] != format!("user-{owner}.slice")
            || parts[2] != format!("user@{owner}.service")
        {
            return None;
        }
        (false, &parts[3..])
    } else {
        if parts[0] == "machine.slice" || !parts[0].ends_with(".slice") {
            return None;
        }
        (true, &parts[..])
    };
    let mut at = rest.iter().skip_while(|p| p.ends_with(".slice"));
    let unit = *at.next()?;
    // Delegated cgroups may be nested below a real service. They are not another
    // host service; reject an ambiguous path instead of routing to a foreign manager.
    if !catalog::valid_service(unit) || at.any(|p| p.ends_with(".service") || p.ends_with(".slice"))
    {
        return None;
    }
    Some(ServiceRef {
        system,
        unit: unit.into(),
    })
}
fn contains_group(unit: &str, proc: &str) -> bool {
    unit.starts_with('/')
        && unit.len() > 1
        && (proc == unit || proc.strip_prefix(unit).is_some_and(|s| s.starts_with('/')))
}
fn proc_group(files: &ProcessFiles, id: Identity) -> io::Result<String> {
    if Identity::from(&files.stat()?) != id {
        return Err(io::Error::from(io::ErrorKind::NotFound));
    }
    let s = files.read("cgroup")?;
    let path = unified(std::str::from_utf8(&s).unwrap_or(""))
        .ok_or_else(|| io::Error::new(io::ErrorKind::Unsupported, "No unified cgroup"))?;
    Ok(path.to_owned())
}
pub fn confirmed_service(id: Identity) -> io::Result<ServiceRef> {
    let f = ProcessFiles::open(id.pid)?;
    let group = proc_group(&f, id)?;
    let link = parse_service(&group, rustix::process::getuid().as_raw()).ok_or_else(|| {
        io::Error::new(io::ErrorKind::NotFound, "No service in the current manager")
    })?;
    let (_, actual) = catalog::service_identity(link.system, &link.unit)?;
    if !contains_group(&actual, &group) || proc_group(&f, id)? != group {
        return Err(io::Error::new(
            io::ErrorKind::NotFound,
            "Service or process changed",
        ));
    }
    Ok(link)
}
pub fn service_main(system: bool, unit: &str, rows: &[Process]) -> io::Result<Identity> {
    let first = catalog::service_identity(system, unit)?;
    let (pid, group) = &first;
    let id = rows
        .iter()
        .find(|r| r.identity.pid == *pid)
        .map(|p| p.identity)
        .ok_or_else(|| {
            io::Error::new(io::ErrorKind::NotFound, "No current main process in sample")
        })?;
    let f = ProcessFiles::open(*pid)?;
    let path = proc_group(&f, id)?;
    if !contains_group(group, &path)
        || !parse_service(&path, rustix::process::getuid().as_raw())
            .is_some_and(|s| s.system == system && s.unit == unit)
        || catalog::service_identity(system, unit)? != first
        || proc_group(&f, id)? != path
    {
        return Err(io::Error::new(
            io::ErrorKind::NotFound,
            "Service or process changed",
        ));
    }
    Ok(id)
}
#[cfg(test)]
#[path = "service_tests.rs"]
mod tests;
