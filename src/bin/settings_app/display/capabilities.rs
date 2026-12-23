//! Read only the CTA HDR flags. Do not retain, log or render serial numbers/EDIDs.
use std::{fs, io::Read, path::Path};
fn mask(data: &[u8]) -> Option<u8> {
    if data.len() < 128 || data[..8] != [0, 255, 255, 255, 255, 255, 255, 0] {
        return None;
    }
    let blocks = usize::from(data[126]) + 1;
    let bytes = data.get(..blocks.checked_mul(128)?)?;
    if bytes
        .chunks_exact(128)
        .any(|b| b.iter().fold(0u8, |a, n| a.wrapping_add(*n)) != 0)
    {
        return None;
    }
    let mut mask = 0;
    for block in bytes[128..]
        .chunks_exact(128)
        .filter(|b| b[0] == 2 && b[1] >= 3)
    {
        let end = usize::from(block[2]);
        if end == 0 {
            continue;
        }
        if !(4..=127).contains(&end) {
            return None;
        }
        let mut i = 4;
        while i < end {
            let n = usize::from(block[i] & 31);
            let next = i + 1 + n;
            if next > end {
                return None;
            }
            if block[i] >> 5 == 7 && n >= 3 && block[i + 1] == 6 {
                mask |= block[i + 2];
            }
            i = next;
        }
    }
    Some(mask)
}
pub(super) fn hdr(name: &str) -> Option<&'static str> {
    if name.is_empty()
        || !name
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_'))
    {
        return None;
    }
    let mut heads = fs::read_dir(Path::new("/sys/class/drm"))
        .ok()?
        .flatten()
        .filter_map(|e| {
            let n = e.file_name();
            let n = n.to_str()?.strip_prefix("card")?;
            let (card, conn) = n.split_once('-')?;
            (conn == name && !card.is_empty() && card.bytes().all(|c| c.is_ascii_digit()))
                .then_some(e.path())
        });
    let head = heads.next()?;
    if heads.next().is_some() {
        return None;
    } // Ambiguous name across GPUs.
    if fs::read_to_string(head.join("status")).ok()?.trim() != "connected" {
        return None;
    }
    let mut edid = Vec::new();
    fs::File::open(head.join("edid"))
        .ok()?
        .take(32768)
        .read_to_end(&mut edid)
        .ok()?;
    match mask(&edid)? & 12 {
        4 => Some("PQ"),
        8 => Some("HLG"),
        12 => Some("PQ + HLG"),
        _ => None,
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn detect_only_valid_trusted_blocks() {
        let mut d = vec![0u8; 256];
        d[..8].copy_from_slice(&[0, 255, 255, 255, 255, 255, 255, 0]);
        d[126] = 1;
        fn checksum(block: &mut [u8]) {
            block[127] = 0;
            block[127] = 0u8.wrapping_sub(block.iter().fold(0u8, |a, b| a.wrapping_add(*b)));
        }
        checksum(&mut d[..128]);
        d[128..136].copy_from_slice(&[2, 3, 8, 0, 0xe3, 6, 12, 1]);
        checksum(&mut d[128..]);
        assert_eq!(mask(&d), Some(12));
        d[135] = 0;
        assert_eq!(mask(&d), None);
        d[130] = 7;
        checksum(&mut d[128..]);
        assert_eq!(mask(&d), None);
        assert_eq!(mask(&d[..128]), None);
    }
}
