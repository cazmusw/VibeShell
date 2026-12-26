//! Small, conservative source editor; never evaluates Nix or rewrites an entire AST.
//! A file outside the supported grammar remains editable in the full source view.
use std::{collections::BTreeSet, ops::Range, sync::Arc};

const MAX_BYTES: usize = 256 * 1024;
const MAX_TOKENS: usize = 32_768;
const MAX_DEPTH: usize = 48;
const MAX_FIELDS: usize = 512;

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum LiteralValue {
    Bool(bool),
    Integer(i64),
    Text(String),
}

// Do not derive Debug: this object retains the entire source, not just its public path.
#[derive(Clone)]
pub struct LiteralField {
    pub path: String,
    pub value: LiteralValue,
    snapshot: Arc<str>,
    range: Range<usize>,
}
#[derive(Clone)]
struct Token<'a> {
    text: &'a str,
    start: usize,
    // If an opening delimiter, the matching closing token index.
    close: Option<usize>,
}
fn first_id(b: u8) -> bool {
    b.is_ascii_alphabetic() || b == b'_'
}
fn in_id(b: u8) -> bool {
    first_id(b) || b.is_ascii_digit() || matches!(b, b'-' | b'\'')
}
fn identifier(s: &str) -> bool {
    s.as_bytes().first().is_some_and(|&b| first_id(b)) && s.bytes().all(in_id)
}
fn tokens(src: &str) -> Option<Vec<Token<'_>>> {
    if src.len() > MAX_BYTES || src.contains('\0') {
        return None;
    }
    let b = src.as_bytes();
    let mut i = 0;
    let mut out: Vec<Token<'_>> = Vec::new();
    let mut stack: Vec<(u8, usize)> = Vec::new();
    while i < b.len() {
        let start = i;
        let c = b[i];
        i += 1;
        if c.is_ascii_whitespace() {
            continue;
        }
        if c == b'#' {
            while i < b.len() && b[i] != b'\n' {
                i += 1;
            }
            continue;
        }
        if c == b'/' && b.get(i) == Some(&b'*') {
            let tail = &src[i + 1..];
            let end = tail.find("*/")?;
            if tail[..end].contains("/*") {
                return None;
            }
            i += 1 + end + 2;
            continue;
        }
        let idx = out.len();
        if idx >= MAX_TOKENS {
            return None;
        }
        match c {
            b'"' => {
                loop {
                    let x = *b.get(i)?;
                    i += 1;
                    match x {
                        b'"' => break,
                        b'\\' => {
                            b.get(i)?;
                            i += 1;
                        }
                        // Nested language constructs require a complete language frontend.
                        b'$' if b.get(i) == Some(&b'{') => return None,
                        _ => {}
                    }
                }
            }
            b'{' | b'(' | b'[' => {
                if stack.len() >= MAX_DEPTH {
                    return None;
                }
                stack.push((c, idx));
            }
            b'}' | b')' | b']' => {
                let (open, j) = stack.pop()?;
                if !matches!((open, c), (b'{', b'}') | (b'(', b')') | (b'[', b']')) {
                    return None;
                }
                out[j].close = Some(idx);
            }
            // Indented strings, interpolations, search paths and URI literals are deliberately raw only.
            b'\'' | b'<' | b'$' => return None,
            c if first_id(c) => {
                while i < b.len() && in_id(b[i]) {
                    i += 1;
                }
                if b.get(i) == Some(&b':')
                    && b.get(i + 1).is_some_and(|&v| {
                        v.is_ascii_alphanumeric() || b"/?#+@!$%&'*,-.;=:~_".contains(&v)
                    })
                {
                    return None;
                }
            }
            c if c.is_ascii_digit() || (c == b'-' && b.get(i).is_some_and(u8::is_ascii_digit)) => {
                while i < b.len() && b[i].is_ascii_digit() {
                    i += 1;
                }
            }
            c if !c.is_ascii() => return None,
            _ => {}
        }
        out.push(Token {
            text: &src[start..i],
            start,
            close: None,
        });
    }
    stack.is_empty().then_some(out)
}

fn quoted(s: &str) -> Option<String> {
    let s = s.strip_prefix('"')?.strip_suffix('"')?;
    let mut chars = s.chars().peekable();
    let mut out = String::new();
    while let Some(c) = chars.next() {
        if c == '\\' {
            out.push(match chars.next()? {
                'n' => '\n',
                'r' => '\r',
                't' => '\t',
                '"' => '"',
                '\\' => '\\',
                '$' if chars.peek() == Some(&'{') => '$',
                _ => return None,
            });
        } else {
            out.push(c);
        }
    }
    Some(out)
}
fn encode(v: &str) -> Option<String> {
    if v.len() > MAX_BYTES {
        return None;
    }
    let mut s = String::from("\"");
    let mut a = v.chars().peekable();
    while let Some(c) = a.next() {
        match c {
            '"' => s.push_str("\\\""),
            '\\' => s.push_str("\\\\"),
            '\n' => s.push_str("\\n"),
            '\r' => s.push_str("\\r"),
            '\t' => s.push_str("\\t"),
            '$' if a.peek() == Some(&'{') => s.push_str("\\$"),
            c if c.is_control() => return None,
            c => s.push(c),
        }
    }
    s.push('"');
    Some(s)
}
fn name(s: &str) -> Option<String> {
    let k = if identifier(s) {
        s.to_owned()
    } else {
        quoted(s)?
    };
    if k.is_empty() || k.len() > 256 || k.chars().any(|c| c.is_control()) {
        return None;
    }
    if identifier(&k) { Some(k) } else { encode(&k) }
}
// Conservative UI filter, not a proof of secret absence or an export policy.
fn sensitive(s: &str) -> bool {
    let key = s.to_ascii_lowercase().replace(['-', '_'], "");
    [
        "psk",
        "presharedkey",
        "passphrase",
        "saepassword",
        "password",
        "passwd",
        "apikey",
        "privatekey",
        "credential",
        "secret",
        "token",
        "authorizedkeys",
        "accesskey",
        "signingkey",
    ]
    .iter()
    .any(|p| key.contains(p))
}
fn scalar(s: &str) -> Option<LiteralValue> {
    match s {
        "true" => Some(LiteralValue::Bool(true)),
        "false" => Some(LiteralValue::Bool(false)),
        s if s.starts_with('"') => quoted(s).map(LiteralValue::Text),
        s => s.parse().ok().map(LiteralValue::Integer),
    }
}
struct Index<'a> {
    t: Vec<Token<'a>>,
    source: Arc<str>,
    fields: Vec<LiteralField>,
    explicit: BTreeSet<Vec<String>>,
    terminals: BTreeSet<Vec<String>>,
}
impl Index<'_> {
    fn set(&mut self, open: usize, base: &[String]) -> Option<()> {
        let end = self.t[open].close?;
        let mut i = open + 1;
        while i < end {
            let mut path = base.to_vec();
            loop {
                if path.len() >= MAX_DEPTH {
                    return None;
                }
                path.push(name(self.t.get(i)?.text)?);
                i += 1;
                if self.t.get(i)?.text != "." {
                    break;
                }
                i += 1;
            }
            if self.t.get(i)?.text != "=" {
                return None;
            }
            if !self.explicit.insert(path.clone())
                || (1..path.len()).any(|n| self.terminals.contains(&path[..n]))
            {
                return None;
            }
            i += 1;
            let start = i;
            while i < end && self.t[i].text != ";" {
                // At this level those constructs introduce semicolons of their own.
                if matches!(self.t[i].text, "let" | "with" | "assert") {
                    return None;
                }
                i = self.t[i].close.unwrap_or(i) + 1;
            }
            if i >= end || i == start {
                return None;
            }
            if self.t[start].text == "{" && self.t[start].close == Some(i - 1) {
                self.set(start, &path)?;
            } else {
                // If this becomes a non-attrset, previously declared descendants conflict.
                if self
                    .explicit
                    .range(path.clone()..)
                    .nth(1)
                    .is_some_and(|p| p.starts_with(&path))
                {
                    return None;
                }
                self.terminals.insert(path.clone());
                if i == start + 1
                    && !path.iter().any(|k| sensitive(k))
                    && let Some(value) = scalar(self.t[start].text)
                {
                    if self.fields.len() >= MAX_FIELDS {
                        return None;
                    }
                    let t = &self.t[start];
                    self.fields.push(LiteralField {
                        path: path.join("."),
                        value,
                        snapshot: Arc::clone(&self.source),
                        range: t.start..t.start + t.text.len(),
                    });
                }
            }
            i += 1;
        }
        Some(())
    }
}
fn index(src: &str) -> Option<Vec<LiteralField>> {
    let t = tokens(src)?;
    if t.first()?.text != "{" {
        return None;
    }
    let mut open = 0;
    let head = t[0].close?;
    if head + 1 < t.len() {
        if t.get(head + 1)?.text != ":" || t.get(head + 2)?.text != "{" {
            return None;
        }
        // true/false are predeclared identifiers; a parameter can shadow them.
        if t[1..head]
            .iter()
            .any(|t| matches!(t.text, "true" | "false"))
        {
            return None;
        }
        open = head + 2;
    }
    if t[open].close? + 1 != t.len() {
        return None;
    }
    let mut index = Index {
        t,
        source: Arc::from(src),
        fields: vec![],
        explicit: BTreeSet::new(),
        terminals: BTreeSet::new(),
    };
    index.set(open, &[])?;
    Some(index.fields)
}
pub fn fields(source: &str) -> Vec<LiteralField> {
    index(source).unwrap_or_default()
}
/// Apply only to the same draft from which the control was generated. Disk revision checks
/// and Nix parse/type validation belong to the separate file transaction.
pub fn replace(source: &str, field: &LiteralField, next: &LiteralValue) -> Result<String, String> {
    if source != field.snapshot.as_ref() {
        return Err("source-changed".into());
    }
    let value = match (&field.value, next) {
        (LiteralValue::Bool(_), LiteralValue::Bool(v)) => v.to_string(),
        (LiteralValue::Integer(_), LiteralValue::Integer(v)) if *v != i64::MIN => v.to_string(),
        (LiteralValue::Text(_), LiteralValue::Text(s)) => encode(s).ok_or("unsupported-text")?,
        _ => return Err("type-or-range".into()),
    };
    if source.len() - field.range.len() + value.len() > MAX_BYTES {
        return Err("source-too-large".into());
    }
    let mut edit = source.to_owned();
    edit.replace_range(field.range.clone(), &value);
    Ok(edit)
}
#[cfg(test)]
#[path = "nix_literals_tests.rs"]
mod tests;
