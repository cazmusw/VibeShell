//! SMBIOS type 17 numeric fields only. Never read string tables, SPD contents or serial numbers.
use super::{Path, Telemetry, fs};
use std::io::{self, Read};
#[derive(Debug, PartialEq, Eq)]
struct Module {
    populated: Option<bool>,
    rated: Option<u32>,
    configured: Option<u32>,
}
fn decode(b: &[u8]) -> Option<Module> {
    if b.first() != Some(&17) {
        return None;
    }
    let len = usize::from(*b.get(1)?).min(0x5c);
    let b = b.get(..len)?;
    let word = |i: usize| Some(u16::from_le_bytes(b.get(i..i + 2)?.try_into().ok()?));
    let large = |i: usize| Some(u32::from_le_bytes(b.get(i..i + 4)?.try_into().ok()?));
    let speed = |off, ext| match word(off)? {
        0 => None,
        0xffff => large(ext).filter(|n| *n > 0 && *n <= 0x7fff_ffff),
        v => Some(u32::from(v)),
    };
    let populated = match word(0xc)? {
        0 => Some(false),
        0xffff => None,
        0x7fff => large(0x1c)
            .filter(|v| *v > 0 && *v <= 0x7fff_ffff)
            .map(|_| true),
        _ => Some(true),
    };
    Some(Module {
        populated,
        rated: speed(0x15, 0x54),
        configured: speed(0x20, 0x58),
    })
}
fn record(path: &Path) -> io::Result<Vec<u8>> {
    let mut f = fs::File::open(path)?;
    let mut hdr = [0u8; 2];
    f.read_exact(&mut hdr)?;
    if hdr[0] != 17 || hdr[1] < 14 {
        return Err(io::Error::from(io::ErrorKind::InvalidData));
    }
    let len = usize::from(hdr[1]).min(0x5c);
    let mut b = vec![0; len];
    b[..2].copy_from_slice(&hdr);
    f.read_exact(&mut b[2..])?;
    Ok(b)
}
pub(super) fn inventory(o: &mut Telemetry) {
    let Ok(items) = fs::read_dir("/sys/firmware/dmi/entries") else {
        return;
    };
    let mut slots: Vec<_> = items
        .flatten()
        .filter_map(|e| {
            let n = e
                .file_name()
                .to_str()?
                .strip_prefix("17-")?
                .parse::<usize>()
                .ok()?;
            Some((n, e.path().join("raw")))
        })
        .collect();
    slots.sort_unstable_by_key(|r| r.0);
    let mut used = 0;
    let mut known = 0;
    let total = slots.len();
    for (n, path) in slots {
        let Some(m) = record(&path).ok().and_then(|b| decode(&b)) else {
            continue;
        };
        if let Some(pop) = m.populated {
            known += 1;
            if !pop {
                continue;
            }
            used += 1;
        }
        if let Some(rate) = m.configured {
            o.detail(
                "memory",
                format!("SMBIOS memory device {n} configured rate"),
                format!("{rate} MT/s"),
            );
        }
        if let Some(rate) = m.rated {
            o.detail(
                "memory",
                format!("SMBIOS memory device {n} rated speed"),
                format!("{rate} MT/s"),
            );
        }
    }
    if known > 0 && known == total {
        o.detail(
            "memory",
            "Populated SMBIOS memory devices",
            format!("{used} / {total}"),
        );
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn size_sentinels_extended_rates_and_truncation_are_distinct() {
        let mut b = [0u8; 0x5c];
        b[0] = 17;
        b[1] = 0x5c;
        b[0x0c..0x0e].copy_from_slice(&0x7fffu16.to_le_bytes());
        b[0x1c..0x20].copy_from_slice(&32768u32.to_le_bytes());
        b[0x15..0x17].copy_from_slice(&6400u16.to_le_bytes());
        b[0x20..0x22].copy_from_slice(&0xffffu16.to_le_bytes());
        b[0x58..0x5c].copy_from_slice(&6000u32.to_le_bytes());
        assert_eq!(
            decode(&b),
            Some(Module {
                populated: Some(true),
                rated: Some(6400),
                configured: Some(6000)
            })
        );
        b[0xc..0xe].copy_from_slice(&[0xff; 2]);
        assert_eq!(decode(&b).unwrap().populated, None);
        assert!(decode(&b[..30]).is_none());
        b[1] = 0x1a;
        assert_eq!(decode(&b).unwrap().configured, None);
        b[0xc..0xe].fill(0);
        assert_eq!(decode(&b).unwrap().populated, Some(false));
    }
}
