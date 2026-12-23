//! Inspect only descriptors belonging to the explicitly selected live process; never open their targets.
use super::{Identity, ProcessFiles};
use std::{
    collections::HashSet,
    fs,
    io::{self, BufRead, BufReader, Read},
    net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr},
    path::PathBuf,
};
fn checked(id: Identity) -> io::Result<ProcessFiles> {
    let f = ProcessFiles::open(id.pid)?;
    if Identity::from(&f.stat()?) != id {
        return Err(io::Error::from(io::ErrorKind::NotFound));
    }
    Ok(f)
}
fn links(id: Identity) -> io::Result<Vec<(u32, PathBuf)>> {
    let _f = checked(id)?;
    let mut entries: Vec<_> = fs::read_dir(format!("/proc/{}/fd", id.pid))?
        .filter_map(Result::ok)
        .filter_map(|e| Some((e.file_name().to_str()?.parse::<u32>().ok()?, e.path())))
        .collect();
    entries.sort_unstable_by_key(|x| x.0);
    if entries.len() > 8192 {
        return Err(io::Error::other(
            "Too many descriptors to display (limit 8192)",
        ));
    }
    let out = entries
        .into_iter()
        .filter_map(|(n, p)| Some((n, fs::read_link(p).ok()?)))
        .collect();
    checked(id)?;
    Ok(out)
}
pub fn open_files(id: Identity) -> io::Result<Vec<String>> {
    Ok(links(id)?
        .into_iter()
        .map(|(fd, path)| {
            format!(
                "{fd}: {}",
                path.to_string_lossy()
                    .chars()
                    .map(|c| if c.is_control() { '�' } else { c })
                    .collect::<String>()
            )
        })
        .collect())
}
fn socket_address(s: &str) -> Option<SocketAddr> {
    let (a, p) = s.split_once(':')?;
    let port = u16::from_str_radix(p, 16).ok()?;
    let addr = match a.len() {
        8 => IpAddr::V4(Ipv4Addr::from(
            u32::from_str_radix(a, 16).ok()?.to_ne_bytes(),
        )),
        32 => {
            let mut b = [0u8; 16];
            for (i, word) in a.as_bytes().chunks_exact(8).enumerate() {
                b[i * 4..(i + 1) * 4].copy_from_slice(
                    &u32::from_str_radix(std::str::from_utf8(word).ok()?, 16)
                        .ok()?
                        .to_ne_bytes(),
                )
            }
            IpAddr::V6(Ipv6Addr::from(b))
        }
        _ => return None,
    };
    Some(SocketAddr::new(addr, port))
}
fn describe(proto: &str, line: &str, sockets: &HashSet<u64>) -> Option<String> {
    let f: Vec<_> = line.split_whitespace().collect();
    if proto == "unix" {
        if !sockets.contains(&f.get(6)?.parse().ok()?) {
            return None;
        }
        return Some(format!("UNIX  {}", f.get(7..)?.join(" ")));
    }
    if !sockets.contains(&f.get(9)?.parse().ok()?) {
        return None;
    }
    let local = socket_address(f.get(1)?)?;
    let remote = socket_address(f.get(2)?)?;
    let state = if proto.starts_with("tcp") {
        match *f.get(3)? {
            "01" => "ESTABLISHED",
            "02" => "SYN_SENT",
            "03" => "SYN_RECV",
            "04" => "FIN_WAIT1",
            "05" => "FIN_WAIT2",
            "06" => "TIME_WAIT",
            "07" => "CLOSE",
            "08" => "CLOSE_WAIT",
            "09" => "LAST_ACK",
            "0A" => "LISTEN",
            "0B" => "CLOSING",
            x => x,
        }
    } else {
        ""
    };
    Some(format!(
        "{}  {local} → {remote}  {state}",
        proto.to_uppercase()
    ))
}
pub fn connections(id: Identity) -> io::Result<Vec<String>> {
    let fds = links(id)?;
    let sockets: HashSet<u64> = fds
        .iter()
        .filter_map(|(_, p)| {
            p.to_str()?
                .strip_prefix("socket:[")?
                .strip_suffix(']')?
                .parse()
                .ok()
        })
        .collect();
    if sockets.is_empty() {
        return Ok(vec![]);
    }
    let mut result = Vec::new();
    let mut available = false;
    for proto in ["tcp", "tcp6", "udp", "udp6", "unix"] {
        let path = format!("/proc/{}/net/{proto}", id.pid);
        let Ok(file) = fs::File::open(path) else {
            continue;
        };
        available = true;
        let mut reader = BufReader::new(file.take(8 * 1024 * 1024 + 1));
        let mut count = 0;
        let mut line = String::new();
        loop {
            line.clear();
            let n = reader.read_line(&mut line)?;
            if n == 0 {
                break;
            }
            count += n;
            if count > 8 * 1024 * 1024 {
                return Err(io::Error::other("Socket table exceeds display limit"));
            }
            if let Some(s) = describe(proto, &line, &sockets) {
                result.push(s);
            }
        }
    }
    if !available {
        return Err(io::Error::from(io::ErrorKind::PermissionDenied));
    }
    checked(id)?;
    result.sort_unstable();
    Ok(result)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn does_not_show_another_process_socket() {
        let a = format!("{:08X}", u32::from_ne_bytes([127, 0, 0, 1]));
        let row = format!("1: {a}:0050 00000000:0000 0A 0:0 00:0 00000000 1000 0 42 1");
        assert!(describe("tcp", &row, &HashSet::from([99])).is_none());
        assert_eq!(
            describe("tcp", &row, &HashSet::from([42])).as_deref(),
            Some("TCP  127.0.0.1:80 → 0.0.0.0:0  LISTEN")
        );
    }
}
