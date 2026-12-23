use super::*;
use regex::{Regex, RegexBuilder};
use std::process::{Command, Stdio};

#[derive(Default, Clone)]
pub struct Search {
    pub name: String,
    pub path: String,
    pub extension: String,
    pub kind: String,
    pub pattern: String,
    pub glob: bool,
    pub content: String,
    pub min_size: Option<u64>,
    pub max_size: Option<u64>,
    pub after: Option<i64>,
    pub before: Option<i64>,
}
#[derive(Default, Debug)]
pub struct Matches {
    pub paths: Vec<String>,
    pub eligible: usize,
    pub skipped: usize,
    pub incomplete: bool,
}
fn contains(s: &str, needle: &str) -> bool {
    needle.is_empty() || s.to_lowercase().contains(&needle.to_lowercase())
}
pub(super) fn expression(s: &Search) -> io::Result<Option<Regex>> {
    if s.pattern.is_empty() {
        return Ok(None);
    }
    if s.pattern.len() > 512 {
        return Err(err("Pattern exceeds 512 bytes"));
    }
    let value = if s.glob {
        format!(
            "^(?:{})$",
            regex::escape(&s.pattern)
                .replace(r"\*", ".*")
                .replace(r"\?", ".")
        )
    } else {
        s.pattern.clone()
    };
    RegexBuilder::new(&value)
        .case_insensitive(true)
        .size_limit(1024 * 1024)
        .dfa_size_limit(2 * 1024 * 1024)
        .build()
        .map(Some)
        .map_err(io::Error::other)
}
pub(super) fn matches(e: &Entry, s: &Search, re: Option<&Regex>) -> bool {
    let path = Path::new(&e.path);
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    contains(&name, &s.name)
        && contains(&e.path, &s.path)
        && (s.extension.is_empty()
            || path.extension().is_some_and(|x| {
                x.to_string_lossy().to_lowercase()
                    == s.extension.trim_start_matches('.').to_lowercase()
            }))
        && (s.kind.is_empty() || s.kind == e.kind)
        && s.min_size.is_none_or(|v| e.size.is_some_and(|n| n >= v))
        && s.max_size.is_none_or(|v| e.size.is_some_and(|n| n <= v))
        && s.after.is_none_or(|v| e.modified.is_some_and(|n| n >= v))
        && s.before.is_none_or(|v| e.modified.is_some_and(|n| n <= v))
        && re.is_none_or(|r| r.is_match(&name))
}
pub fn search(path: &Path, s: &Search, pw: Option<&str>, c: &AtomicBool) -> io::Result<Matches> {
    if s.content.len() > 4096 {
        return Err(err("Text query exceeds 4096 bytes"));
    }
    let cat = backend::inspect(path, pw, c)?;
    let mut result = Matches::default();
    let re = expression(s)?;
    let mut ids = Vec::new();
    let mut input_size = 0u64;
    const MAX: u64 = 32 * 1024 * 1024;
    for e in cat.entries {
        check(c)?;
        if !matches(&e, s, re.as_ref()) {
            continue;
        }
        result.eligible += 1;
        if s.content.is_empty() {
            if result.paths.len() < 2000 {
                result.paths.push(e.path)
            } else {
                result.incomplete = true
            }
            continue;
        }
        if e.kind != "file"
            || e.size
                .is_none_or(|n| n > TEXT_LIMIT as u64 || n > MAX - input_size)
            || ids.len() >= 1024
        {
            result.skipped += 1;
            continue;
        }
        input_size += e.size.unwrap_or_default();
        ids.push(e.id);
    }
    if ids.is_empty() {
        return Ok(result);
    }
    let mut text = Vec::new();
    let mut name = String::new();
    let mut skip = false;
    let mut total = 0u64;
    let finish = backend::visit(path, Some(&ids), pw, c, &mut |event| {
        check(c)?;
        match event {
            Event::Entry(e) => {
                text.clear();
                name.clone_from(&e.path);
                skip = e.kind != "file"
            }
            Event::Data(b) => {
                total = total.saturating_add(b.len() as u64);
                if total > MAX {
                    result.incomplete = true;
                    return Err(err("Content search byte budget exhausted"));
                }
                if !skip {
                    if b.len() > TEXT_LIMIT.saturating_sub(text.len()) || b.contains(&0) {
                        skip = true
                    } else {
                        text.extend_from_slice(b)
                    }
                }
            }
            Event::End => {
                if let Ok(t) = std::str::from_utf8(&text)
                    && !skip
                {
                    if contains(t, &s.content) {
                        result.paths.push(name.clone())
                    }
                } else {
                    result.skipped += 1;
                }
            }
        }
        Ok(())
    });
    check(c)?;
    if !result.incomplete {
        finish?
    }
    Ok(result)
}
pub(super) fn manifest(
    path: &Path,
    pw: Option<&str>,
    c: &AtomicBool,
    strict: bool,
) -> io::Result<BTreeMap<String, String>> {
    let cat = backend::inspect(path, pw, c)?;
    if cat.entries.len() > ENTRY_LIMIT || cat.total_size.is_some_and(|n| n > WORK_LIMIT) {
        return Err(err("Comparison exceeds 250000 entries or 4 GiB"));
    }
    let mut map = BTreeMap::new();
    let mut file = None;
    let mut total = 0u64;
    let mut entries = 0;
    backend::visit(path, None, pw, c, &mut |event| {
        check(c)?;
        match event {
            Event::Entry(e) => {
                entries += 1;
                if entries > ENTRY_LIMIT {
                    return Err(err("Entry budget exceeded"));
                }
                let name = e.path.trim_end_matches('/').to_owned();
                if map.contains_key(&name) {
                    return Err(err("Ambiguous duplicate archive path"));
                }
                if e.kind == "file" {
                    file = Some((name, Sha256::new(), 0u64, e.size))
                } else {
                    if strict && e.kind != "directory" {
                        return Err(err(
                            "Link or special member cannot be converted without metadata loss",
                        ));
                    }
                    map.insert(name, e.kind.clone());
                }
            }
            Event::Data(b) => {
                total = total.saturating_add(b.len() as u64);
                if total > WORK_LIMIT {
                    return Err(err("4 GiB verification budget exceeded"));
                }
                if let Some((_, h, len, _)) = &mut file {
                    h.update(b);
                    *len += b.len() as u64;
                }
            }
            Event::End => {
                if let Some((name, h, len, n)) = file.take() {
                    if n.is_some_and(|v| v != len) {
                        return Err(err("Incomplete file"));
                    }
                    map.insert(name, format!("file:{len}:{}", hex_bytes(&h.finalize())));
                }
            }
        }
        Ok(())
    })?;
    if entries != cat.entries.len() || file.is_some() {
        return Err(err("Partial archive traversal"));
    }
    Ok(map)
}
#[derive(Debug, Default)]
pub struct Comparison {
    pub equal: usize,
    pub changed: usize,
    pub added: usize,
    pub removed: usize,
    pub examples: Vec<String>,
}
pub fn compare(a: &Path, b: &Path, pw: Option<&str>, c: &AtomicBool) -> io::Result<Comparison> {
    let l = manifest(a, pw, c, true)?;
    let r = manifest(b, pw, c, true)?;
    let keys: BTreeSet<_> = l.keys().chain(r.keys()).collect();
    let mut result = Comparison::default();
    for k in keys {
        check(c)?;
        let reason = match (l.get(k), r.get(k)) {
            (Some(x), Some(y)) if x == y => {
                result.equal += 1;
                continue;
            }
            (Some(_), Some(_)) => {
                result.changed += 1;
                "≠"
            }
            (Some(_), None) => {
                result.removed += 1;
                "−"
            }
            _ => {
                result.added += 1;
                "+"
            }
        };
        if result.examples.len() < 200 {
            result.examples.push(format!("{reason} {k}"));
        }
    }
    Ok(result)
}
#[derive(Clone, Copy, Debug)]
pub enum DigestKind {
    Crc32,
    Sha256,
    Sha512,
    Blake3,
    Md5,
    Sha1,
}
impl DigestKind {
    pub fn label(self) -> &'static str {
        match self {
            Self::Crc32 => "CRC32",
            Self::Sha256 => "SHA-256",
            Self::Sha512 => "SHA-512",
            Self::Blake3 => "BLAKE3",
            Self::Md5 => "MD5",
            Self::Sha1 => "SHA-1",
        }
    }
}
fn trusted_tool(var: &str) -> io::Result<PathBuf> {
    (match var {
        "MOSAIC_ARCHIVE_CKSUM" => option_env!("MOSAIC_ARCHIVE_CKSUM"),
        "MOSAIC_ARCHIVE_B3SUM" => option_env!("MOSAIC_ARCHIVE_B3SUM"),
        _ => None,
    })
    .map(PathBuf::from)
    .filter(|p| p.is_absolute() && p.is_file())
    .ok_or_else(|| err(&format!("Packaged tool unavailable: {var}")))
}
pub fn checksum(
    path: &Path,
    member: Option<&Entry>,
    kind: DigestKind,
    pw: Option<&str>,
    c: &AtomicBool,
) -> io::Result<String> {
    let b3 = matches!(kind, DigestKind::Blake3);
    let mut cmd = Command::new(trusted_tool(if b3 {
        "MOSAIC_ARCHIVE_B3SUM"
    } else {
        "MOSAIC_ARCHIVE_CKSUM"
    })?);
    if b3 {
        cmd.arg("--raw");
    } else {
        cmd.args([
            "--raw",
            "-a",
            match kind {
                DigestKind::Crc32 => "crc32b",
                DigestKind::Md5 => "md5",
                DigestKind::Sha1 => "sha1",
                _ => "sha2",
            },
        ]);
        if matches!(kind, DigestKind::Sha256 | DigestKind::Sha512) {
            cmd.args([
                "-l",
                if matches!(kind, DigestKind::Sha256) {
                    "256"
                } else {
                    "512"
                },
            ]);
        }
    }
    let mut child = cmd
        .env_clear()
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()?;
    let mut sink = child
        .stdin
        .take()
        .ok_or_else(|| err("Checksum input unavailable"))?;
    let written = if let Some(e) = member {
        stream_one(path, e, pw, c, &mut sink, WORK_LIMIT, false).map(|_| ())
    } else {
        regular(path).and_then(|f| copy_cancel(f, &mut sink, c).map(|_| ()))
    };
    drop(sink);
    if let Err(error) = written {
        let _ = child.kill();
        let _ = child.wait();
        return Err(error);
    }
    let output = child.wait_with_output()?;
    let bytes = match kind {
        DigestKind::Crc32 => 4,
        DigestKind::Md5 => 16,
        DigestKind::Sha1 => 20,
        DigestKind::Sha512 => 64,
        _ => 32,
    };
    if !output.status.success() || output.stdout.len() != bytes {
        return Err(err("Digest backend failed"));
    }
    Ok(output.stdout.iter().map(|b| format!("{b:02x}")).collect())
}
pub fn verify_checksum_file(path: &Path, label: &str, expected: &str) -> io::Result<bool> {
    let mut bytes = Vec::new();
    regular(path)?
        .take(1024 * 1024 + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() > 1024 * 1024 {
        return Err(err("Checksum file exceeds 1 MiB"));
    }
    let s = std::str::from_utf8(&bytes).map_err(io::Error::other)?;
    let mut values = s.lines().filter_map(|line| {
        let (v, p) = line.split_once(' ')?;
        let n = p
            .trim_start_matches(' ')
            .strip_prefix('*')
            .unwrap_or_else(|| p.trim_start_matches(' '));
        (n == label && v.len() == expected.len() && v.bytes().all(|b| b.is_ascii_hexdigit()))
            .then_some(v)
    });
    let v = values
        .next()
        .ok_or_else(|| err("No checksum for the selected item"))?;
    if values.next().is_some() {
        return Err(err("Ambiguous checksum file"));
    }
    Ok(v.eq_ignore_ascii_case(expected))
}
pub fn integrity(path: &Path, pw: Option<&str>, c: &AtomicBool) -> io::Result<Integrity> {
    let now = Instant::now();
    let cat = backend::inspect(path, pw, c)?;
    let expected = cat.entries.iter().filter(|e| e.kind == "file").count() as u64;
    let checked = match backend::test(path, pw, c) {
        Ok(n) => n,
        Err(issue) => {
            check(c)?;
            if pw.is_some() {
                return Err(err(&format!(
                    "Encrypted integrity test incomplete: {issue}"
                )));
            }
            if cat.archive_size > 256 << 20 || cat.entries.len() > 10_000 {
                return Err(err(&format!(
                    "Integrity test incomplete: {issue}. Member attribution not retried on a large archive"
                )));
            }
            let mut last = String::new();
            let mut active = false;
            let mut completed = 0u64;
            let limits = crate::security::Limits {
                max_bytes: 256 << 20,
                max_file_bytes: 256 << 20,
                timeout_seconds: 30,
                ..Default::default()
            };
            let _ = backend::visit_with_limits(path, None, None, c, &limits, &mut |event| {
                match event {
                    Event::Entry(e) => {
                        active = e.kind == "file";
                        last = e
                            .path
                            .chars()
                            .filter(|v| !v.is_control())
                            .take(200)
                            .collect();
                    }
                    Event::End => {
                        if active {
                            completed += 1;
                        }
                        active = false;
                    }
                    Event::Data(_) => {}
                }
                Ok(())
            });
            check(c)?;
            return Err(err(&format!(
                "Incomplete integrity check: {completed}/{expected} regular files read; at least one error. Last entry: {last}. {} ms. {issue}",
                now.elapsed().as_millis()
            )));
        }
    };
    if checked != expected {
        return Err(err(
            "Partial integrity test; archive is not certified healthy",
        ));
    }
    Ok(Integrity {
        checked,
        elapsed_ms: now.elapsed().as_millis(),
        format: cat.format,
    })
}
pub struct Integrity {
    pub checked: u64,
    pub elapsed_ms: u128,
    pub format: String,
}
