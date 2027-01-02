//! Read a bounded number of bytes via a single ordinary file descriptor.
//! This is an inspection result, never permission to execute a file.
use super::R;
use serde_json::{json, Value};
use std::fs::{File, OpenOptions};
use std::os::unix::fs::{FileExt, MetadataExt, OpenOptionsExt};
use std::path::Path;
fn u16(b: &[u8], i: usize) -> R<u16> {
    Ok(u16::from_le_bytes(
        b.get(i..i + 2)
            .ok_or("truncated 16-bit field")?
            .try_into()?,
    ))
}
fn u32(b: &[u8], i: usize) -> R<u32> {
    Ok(u32::from_le_bytes(
        b.get(i..i + 4)
            .ok_or("truncated 32-bit field")?
            .try_into()?,
    ))
}
struct Source {
    file: File,
    size: u64,
}
impl Source {
    fn read(&self, off: u64, n: usize) -> R<Vec<u8>> {
        if n > 256 * 1024 || off.checked_add(n as u64).is_none_or(|end| end > self.size) {
            return Err("range outside file".into());
        }
        let mut b = vec![0; n];
        self.file.read_exact_at(&mut b, off)?;
        Ok(b)
    }
}
#[derive(Clone)]
struct Section {
    name: Vec<u8>,
    va: u32,
    raw: u32,
    len: u32,
}
fn map(sections: &[Section], rva: u32, n: u32) -> Option<u64> {
    let mut hits = sections.iter().filter_map(|s| {
        let d = rva.checked_sub(s.va)?;
        (d.checked_add(n)? <= s.len).then(|| u64::from(s.raw) + u64::from(d))
    });
    let first = hits.next()?;
    hits.next().is_none().then_some(first)
}
fn contains(raw: &[u8], needle: &[u8]) -> bool {
    raw.windows(needle.len()).any(|x| x == needle)
}
fn marker(raw: &[u8], s: &str) -> bool {
    contains(raw, s.as_bytes())
        || contains(
            raw,
            &s.encode_utf16()
                .flat_map(u16::to_le_bytes)
                .collect::<Vec<_>>(),
        )
}
fn imports(src: &Source, secs: &[Section], (rva, size): (u32, u32)) -> R<Vec<String>> {
    if rva == 0 && size == 0 {
        return Ok(vec![]);
    }
    let start = map(secs, rva, size).ok_or("unmapped import table")?;
    let mut hints = Vec::new();
    let mut ended = false;
    for i in 0..(size / 20).min(256) {
        let d = src.read(start + u64::from(i) * 20, 20)?;
        if d.iter().all(|b| *b == 0) {
            ended = true;
            break;
        }
        let name = u32(&d, 12)?;
        let mut raw = Vec::new();
        let mut term = false;
        for j in 0..128 {
            let rr = name.checked_add(j).ok_or("overflow in import name")?;
            let off = map(secs, rr, 1).ok_or("invalid import name")?;
            let v = src.read(off, 1)?[0];
            if v == 0 {
                term = true;
                break;
            }
            if !v.is_ascii_graphic() {
                return Err("invalid import name".into());
            }
            raw.push(v.to_ascii_lowercase())
        }
        if !term {
            return Err("import name exceeds inspection limit".into());
        }
        let s = std::str::from_utf8(&raw)?;
        let name = match s {
            "d3d9.dll" | "d3d10.dll" | "d3d11.dll" | "d3d12.dll" | "dxgi.dll" => Some("DirectX"),
            "mscoree.dll" => Some("CLR"),
            "webview2loader.dll" => Some("WebView2"),
            "jvm.dll" | "java.dll" => Some("Java"),
            _ => None,
        };
        if let Some(label) = name {
            if !hints.iter().any(|s| s == label) {
                hints.push(label.to_owned())
            }
        }
    }
    if !ended {
        return Err("unterminated or oversized import table".into());
    }
    Ok(hints)
}
fn resource_child(
    src: &Source,
    base: u64,
    size: u32,
    at: u32,
    id: Option<u32>,
) -> R<Option<(bool, u32)>> {
    let bounded = |p: u32, n: u32| -> R<u64> {
        if p.checked_add(n).is_none_or(|x| x > size) {
            return Err("resource directory bounds".into());
        }
        Ok(base + u64::from(p))
    };
    let d = src.read(bounded(at, 16)?, 16)?;
    let count = u32::from(u16(&d, 12)?) + u32::from(u16(&d, 14)?);
    if count > 4096 {
        return Err("large resource directory".into());
    }
    let off = at.checked_add(16).ok_or("resource overflow")?;
    let entries = src.read(bounded(off, count * 8)?, (count * 8) as usize)?;
    for el in entries.chunks_exact(8) {
        let name = u32(el, 0)?;
        if id.is_none_or(|n| name == n) {
            let child = u32(el, 4)?;
            return Ok(Some((child >> 31 == 1, child & 0x7fff_ffff)));
        }
    }
    Ok(None)
}
fn version_info(
    src: &Source,
    secs: &[Section],
    (rva, size): (u32, u32),
) -> R<serde_json::Map<String, Value>> {
    let mut values = serde_json::Map::new();
    if rva == 0 && size == 0 {
        return Ok(values);
    }
    let base = map(secs, rva, size).ok_or("unmapped resource directory")?;
    let Some((true, ty)) = resource_child(src, base, size, 0, Some(16))? else {
        return Ok(values);
    };
    let Some((true, name)) = resource_child(src, base, size, ty, None)? else {
        return Ok(values);
    };
    let Some((false, data)) = resource_child(src, base, size, name, None)? else {
        return Ok(values);
    };
    if data.checked_add(16).is_none_or(|a| a > size) {
        return Err("resource data bounds".into());
    }
    let el = src.read(base + u64::from(data), 16)?;
    let n = u32(&el, 4)?;
    if n > 65535 {
        return Err("version info too large".into());
    }
    let at = map(secs, u32(&el, 0)?, n).ok_or("unmapped version info")?;
    let raw = src.read(at, n as usize)?;
    fn block(
        raw: &[u8],
        level: usize,
        out: &mut serde_json::Map<String, Value>,
        nodes: &mut u32,
    ) -> R<usize> {
        *nodes += 1;
        if *nodes > 256 {
            return Err("too many version fields".into());
        }
        let len = u16(raw, 0)? as usize;
        let input = raw.get(..len).ok_or("version block bounds")?;
        let n = u16(input, 2)? as usize;
        let ty = u16(input, 4)?;
        let mut key = Vec::new();
        let mut pos = 6;
        loop {
            let c = u16(input, pos)?;
            pos += 2;
            if c == 0 {
                break;
            }
            if key.len() >= 256 {
                return Err("version key too long".into());
            }
            key.push(c)
        }
        let key = String::from_utf16(&key)?;
        let p = (pos + 3) & !3;
        let bytes = if ty == 1 { n * 2 } else { n };
        let end = p + bytes;
        if bytes != 0 && end > len {
            return Err("invalid version value".into());
        }
        let descend = match level {
            0 => {
                if key != "VS_VERSION_INFO" {
                    return Err("invalid version root".into());
                }
                true
            }
            1 => key == "StringFileInfo",
            2 => key.len() == 8 && key.bytes().all(|c| c.is_ascii_hexdigit()),
            3 => {
                if [
                    "CompanyName",
                    "ProductName",
                    "FileDescription",
                    "FileVersion",
                    "ProductVersion",
                    "OriginalFilename",
                ]
                .contains(&key.as_str())
                    && ty == 1
                    && bytes > 0
                {
                    let u: Vec<_> = input[p..end]
                        .chunks_exact(2)
                        .map(|p| u16::from_le_bytes([p[0], p[1]]))
                        .take_while(|c| *c != 0)
                        .take(512)
                        .collect();
                    let v: String = String::from_utf16(&u)?
                        .chars()
                        .filter(|c| {
                            !c.is_control()
                                && !matches!(*c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}')
                        })
                        .collect();
                    out.entry(key).or_insert(Value::String(v));
                }
                false
            }
            _ => false,
        };
        if descend {
            let mut child = (end + 3) & !3;
            while child + 6 <= len {
                let used = block(&input[child..], level + 1, out, nodes)?;
                child += (used + 3) & !3;
            }
        }
        Ok(len)
    }
    block(&raw, 0, &mut values, &mut 0)?;
    Ok(values)
}

fn inspect_pe(src: &Source, head: &[u8]) -> R<Value> {
    let off = u64::from(u32(head, 60)?);
    if !(64..=16 * 1024 * 1024).contains(&off) {
        return Err("invalid DOS/PE header offset".into());
    }
    let hdr = src.read(off, 24)?;
    if !hdr.starts_with(b"PE\0\0") {
        if hdr.starts_with(b"NE") || hdr.starts_with(b"LE") || hdr.starts_with(b"LX") {
            return Ok(
                json!({"kind":"unsupported","family":"legacy","reason":"16-bit/legacy executable","can_launch":false}),
            );
        }
        return Err("unrecognized DOS image; not a valid PE".into());
    }
    let machine = u16(&hdr, 4)?;
    let count = u16(&hdr, 6)? as usize;
    let optlen = u16(&hdr, 20)? as usize;
    let flags = u16(&hdr, 22)?;
    if !(1..=96).contains(&count) || !(96..=4096).contains(&optlen) {
        return Err("invalid section count or optional header size".into());
    }
    let opt = src.read(off + 24, optlen)?;
    let magic = u16(&opt, 0)?;
    let dir = match magic {
        0x10b => 96,
        0x20b => 112,
        _ => return Err("bad PE optional magic".into()),
    };
    let arch = match machine {
        0x14c => "x86",
        0x8664 => "x86-64",
        0x1c0 | 0x1c2 | 0x1c4 => "ARM",
        0xaa64 => "ARM64",
        _ => "unknown",
    };
    if (matches!(arch, "x86" | "ARM") && magic != 0x10b)
        || (matches!(arch, "x86-64" | "ARM64") && magic != 0x20b)
    {
        return Err("machine/optional-header mismatch".into());
    }
    let data_dirs = u32(&opt, dir - 4)? as usize;
    if data_dirs > (optlen - dir) / 8 {
        return Err("truncated PE data directories".into());
    }
    let table_off = off + 24 + optlen as u64;
    let table = src.read(table_off, count * 40)?;
    let headers = u64::from(u32(&opt, 60)?);
    if headers < table_off + table.len() as u64 || headers > src.size {
        return Err("invalid declared image headers".into());
    }
    let mut sections = Vec::new();
    let mut end = headers;
    let mut intervals = vec![];
    for e in table.chunks_exact(40) {
        let len = u32(e, 16)?;
        let raw = u32(e, 20)?;
        let last = u64::from(raw) + u64::from(len);
        if len > 0 {
            if u64::from(raw) < headers
                || last > src.size
                || intervals
                    .iter()
                    .any(|&(a, b)| u64::from(raw) < b && last > a)
            {
                return Err("overlapping or truncated section".into());
            }
            end = end.max(last);
            intervals.push((u64::from(raw), last));
        }
        sections.push(Section {
            name: e[..8].iter().copied().take_while(|c| *c != 0).collect(),
            raw,
            len,
            va: u32(e, 12)?,
        });
    }
    let subsystem = match u16(&opt, 68)? {
        2 => "gui",
        3 => "console",
        1 => "native",
        10..=13 => "firmware",
        _ => "other",
    };
    if !matches!(arch, "x86" | "x86-64")
        || flags & 0x2000 != 0
        || flags & 2 == 0
        || !matches!(subsystem, "console" | "gui")
    {
        return Ok(
            json!({"kind":"unsupported","family":"PE","arch":arch,"subsystem":subsystem,"can_launch":false,"reason":"architecture, DLL, driver or subsystem not supported by this application launcher"}),
        );
    }
    let dd = |idx: usize| -> R<(u32, u32)> {
        if idx >= data_dirs {
            Ok((0, 0))
        } else {
            Ok((u32(&opt, dir + idx * 8)?, u32(&opt, dir + idx * 8 + 4)?))
        }
    };
    let mut warnings = Vec::new();
    let dependencies = imports(src, &sections, dd(1)?).unwrap_or_else(|_| {
        warnings.push("bounded import inspection unavailable");
        vec![]
    });
    let metadata = version_info(src, &sections, dd(2)?).unwrap_or_else(|_| {
        warnings.push("bounded version-resource inspection unavailable");
        serde_json::Map::new()
    });
    let (cr, cs) = dd(14)?;
    let clr = if cr == 0 && cs == 0 {
        false
    } else {
        if cs < 72 {
            return Err("truncated CLR header".into());
        }
        let o = map(&sections, cr, 72).ok_or("unmapped CLR header")?;
        let cb = u32(&src.read(o, 8)?, 0)?;
        if cb < 72 || cb > cs {
            return Err("invalid CLR header size".into());
        }
        true
    };
    let mut chunks = Vec::new();
    let mut budget = 512 * 1024;
    for s in &sections {
        if [&b".rsrc"[..], &b".data"[..], &b".wixburn"[..]].contains(&s.name.as_slice()) {
            let n = (s.len as usize).min(65536).min(budget);
            if n != 0 {
                chunks.push(src.read(s.raw.into(), n)?);
                budget -= n;
            }
        }
    }
    let front = src.read(end, (src.size - end).min(128 * 1024) as usize)?;
    let sfx = front.starts_with(b"PK\x03\x04")
        || front.starts_with(b"7z\xbc\xaf\x27\x1c")
        || front.starts_with(b"Rar!\x1a\x07");
    chunks.push(front);
    if src.size - end > 128 * 1024 {
        chunks.push(src.read(src.size - 65536, 65536)?)
    }
    let specs: &[(&str, &[&str])] = &[
        ("Inno Setup", &["Inno Setup Setup Data"]),
        ("InstallShield", &["InstallShield"]),
        ("Squirrel", &["Squirrel"]),
        ("WiX Burn", &["WixBundle"]),
        ("MSI Bootstrapper", &["MsiBootstrapper"]),
    ];
    let mut hits: Vec<_> = specs
        .iter()
        .filter(|(_, ms)| chunks.iter().any(|c| ms.iter().any(|s| marker(c, s))))
        .map(|(name, _)| *name)
        .collect();
    if chunks.iter().any(|c| {
        contains(c, b"\xef\xbe\xad\xdeNullsoftInst") || marker(c, "Nullsoft Install System")
    }) {
        hits.push("NSIS")
    }
    let (kind, family, suggestion, reason) = if hits.len() == 1 {
        (
            "installer",
            hits[0],
            "install",
            "installer-family marker; not a signature or execution permission",
        )
    } else if hits.len() > 1 {
        (
            "choice",
            "PE",
            "choose",
            "conflicting installer-family hints",
        )
    } else if sfx {
        (
            "choice",
            "PE",
            "inspect-archive",
            "recognizable archive header at start of overlay; payload not tested",
        )
    } else if subsystem == "console" {
        ("choice", "PE", "terminal", "console subsystem")
    } else {
        (
            "choice",
            "PE",
            "launch",
            "GUI subsystem; application purpose not proven",
        )
    };
    Ok(
        json!({"kind":kind,"family":family,"arch":arch,"subsystem":subsystem,"managed_runtime":clr,"version_metadata":metadata,"unverified_metadata":true,"import_hints":dependencies,"inspection_warnings":warnings,"suggestion":suggestion,"can_launch":true,"reason":reason}),
    )
}
pub(crate) fn shortcut_target(head: &[u8]) -> Option<String> {
    // Local LinkInfo only. No shell expansion, relative argument or UNC resolution.
    if head.len() < 76
        || !head.starts_with(&[
            76, 0, 0, 0, 1, 20, 2, 0, 0, 0, 0, 0, 192, 0, 0, 0, 0, 0, 0, 70,
        ])
    {
        return None;
    }
    let flags = u32(head, 20).ok()?;
    if flags & 2 == 0 || flags & (0x20 | 0x80 | 0x200) != 0 {
        return None;
    }
    let mut at = 76usize;
    if flags & 1 != 0 {
        at += 2 + usize::from(u16(head, at).ok()?);
    }
    let n = usize::try_from(u32(head, at).ok()?).ok()?;
    let data = head.get(at..at.checked_add(n)?)?;
    let hdr = usize::try_from(u32(data, 4).ok()?).ok()?;
    if hdr < 0x1c || hdr > n || u32(data, 8).ok()? != 1 {
        return None;
    }
    let wide = hdr >= 0x24 && u32(data, 0x1c).ok()? != 0;
    let field = |idx| -> Option<String> {
        let off = u32(data, idx).ok()? as usize;
        if off == 0 {
            return Some(String::new());
        }
        if off < hdr {
            return None;
        }
        let b = data.get(off..)?;
        if wide {
            let stop = b.chunks_exact(2).position(|w| w == [0, 0])?;
            if stop > 4096 {
                return None;
            }
            let v: Vec<_> = b
                .chunks_exact(2)
                .take(stop)
                .map(|w| u16::from_le_bytes([w[0], w[1]]))
                .collect();
            String::from_utf16(&v).ok()
        } else {
            let stop = b.iter().position(|c| *c == 0)?;
            if stop > 4096 || !b[..stop].is_ascii() {
                return None;
            }
            Some(std::str::from_utf8(&b[..stop]).ok()?.to_owned())
        }
    };
    let mut base = field(if wide { 0x1c } else { 16 })?.replace('/', "\\");
    let suffix = field(if wide { 0x20 } else { 24 })?.replace('/', "\\");
    if !base
        .get(..3)
        .is_some_and(|s| s.eq_ignore_ascii_case("c:\\"))
        || suffix.starts_with('\\')
        || suffix.contains(':')
    {
        return None;
    }
    if !suffix.is_empty()
        && !base
            .to_ascii_lowercase()
            .ends_with(&suffix.to_ascii_lowercase())
    {
        if !base.ends_with('\\') {
            base.push('\\')
        }
        base.push_str(&suffix)
    }
    if base[3..].split('\\').any(|p| {
        p.is_empty()
            || p == "."
            || p == ".."
            || p.ends_with('.')
            || p.ends_with(' ')
            || p.chars().any(|c| c.is_control() || ":*?<>|\"".contains(c))
    }) {
        return None;
    }
    Some(base)
}
fn text_sample(b: &[u8]) -> Option<String> {
    if b.starts_with(&[255, 254]) {
        let raw = &b[2..];
        if !raw.len().is_multiple_of(2) {
            return None;
        }
        let words: Vec<_> = raw
            .chunks_exact(2)
            .map(|p| u16::from_le_bytes([p[0], p[1]]))
            .collect();
        return String::from_utf16(&words)
            .ok()
            .filter(|s| !s.contains('\0'));
    }
    if b.contains(&0) {
        return None;
    }
    Some(String::from_utf8_lossy(b.strip_prefix(&[239, 187, 191]).unwrap_or(b)).into_owned())
}
pub fn inspect(path: &Path) -> R<Value> {
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK | libc::O_NOFOLLOW)
        .open(path)?;
    inspect_pinned(path, &file)
}
/// Classify the caller's pinned descriptor, not a second open of a path.
pub(crate) fn inspect_pinned(path: &Path, file: &std::fs::File) -> R<Value> {
    let file = file.try_clone()?;
    let meta = file.metadata()?;
    if !meta.is_file() || meta.len() == 0 {
        return Err("expected nonempty local regular file".into());
    }
    let src = Source {
        file,
        size: meta.len(),
    };
    let ext = path
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    let head = src.read(0, src.size.min(65536) as usize)?;
    let mut result = if head.starts_with(b"MZ") {
        inspect_pe(&src, &head)?
    } else if matches!(ext.as_str(), "msi" | "msp") {
        if !head.starts_with(&[208, 207, 17, 224, 161, 177, 26, 225])
            || head.len() < 512
            || u16(&head, 28)? != 0xfffe
        {
            return Err("not a Windows Installer compound file".into());
        }
        let shift = u16(&head, 30)?;
        let major = u16(&head, 26)?;
        if !matches!((major, shift), (3, 9) | (4, 12)) {
            return Err("unsupported CFB sector layout".into());
        }
        let sector = 1u64 << shift;
        let root = src.read((u64::from(u32(&head, 48)?) + 1) * sector, 128)?;
        let cls = if ext == "msi" { 0x84 } else { 0x86 };
        if root[66] != 5
            || root[80..96]
                != [
                    cls, 0x10, 0x0c, 0x00, 0x00, 0x00, 0x00, 0x00, 0xc0, 0, 0, 0, 0, 0, 0, 0x46,
                ]
        {
            return Err("compound file is not the selected Installer class".into());
        }
        json!({"kind":if ext=="msi"{"installer"}else{"patch"},"family":ext.to_ascii_uppercase(),"reason":"CFB root storage CLSID","suggestion":if ext=="msi"{"install"}else{"select-environment"}})
    } else if ext == "lnk" {
        if head.len() < 76
            || !head.starts_with(&[
                76, 0, 0, 0, 1, 20, 2, 0, 0, 0, 0, 0, 192, 0, 0, 0, 0, 0, 0, 70,
            ])
        {
            return Err("invalid Shell Link header".into());
        }
        json!({"kind":"shortcut","family":"LNK","unverified_local_target":shortcut_target(&head),"suggestion":"review-target","reason":"Shell Link header; target not authorized by header alone"})
    } else if matches!(ext.as_str(), "reg" | "cmd" | "bat") {
        let text = text_sample(&head).ok_or("expected a Windows text file")?;
        if ext == "reg"
            && !matches!(
                text.lines().next().unwrap_or("").trim(),
                "REGEDIT4" | "Windows Registry Editor Version 5.00"
            )
        {
            return Err("unknown registry file header".into());
        }
        json!({"kind":if ext=="reg"{"registry"}else{"script"},"family":ext.to_ascii_uppercase(),"suggestion":if ext=="reg"{"confirm-import"}else{"terminal"}})
    } else {
        return Err("unknown file content; nothing executed".into());
    };
    let after = src.file.metadata()?;
    let here = path.symlink_metadata()?;
    let stamp = |m: &std::fs::Metadata| {
        (
            m.dev(),
            m.ino(),
            m.len(),
            m.mtime(),
            m.mtime_nsec(),
            m.ctime(),
            m.ctime_nsec(),
        )
    };
    if stamp(&after) != stamp(&meta) || stamp(&here) != stamp(&meta) {
        return Err("file changed while inspecting".into());
    }
    result["executed"] = json!(false);
    result["requires_confirmation"] = json!(true);
    Ok(result)
}
