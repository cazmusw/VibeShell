//! Strict UTF-8 input; duplicate keys (including escaped aliases) are errors.
//! Decode scalar tokens with serde_json, but build containers explicitly: an
//! ordinary object named "$serde_json::private::Number" must remain an object.
use serde_json::{Map, Value};

pub(super) fn decode(raw: &[u8]) -> Result<Value, String> {
    if raw.len() > super::MAX_BYTES {
        return Err("JSON exceeds the size limit".into());
    }
    let mut s = Parser { raw, at: 0 };
    let v = s.value(0)?;
    s.ws();
    if s.at != raw.len() {
        return Err(s.invalid());
    }
    Ok(v)
}
struct Parser<'a> {
    raw: &'a [u8],
    at: usize,
}
impl Parser<'_> {
    fn invalid(&self) -> String {
        format!("Invalid JSON at byte {}", self.at)
    }
    fn ws(&mut self) {
        while matches!(self.raw.get(self.at), Some(b' ' | b'\t' | b'\r' | b'\n')) {
            self.at += 1
        }
    }
    fn eat(&mut self, b: u8) -> bool {
        self.ws();
        if self.raw.get(self.at) == Some(&b) {
            self.at += 1;
            true
        } else {
            false
        }
    }
    fn string(&mut self) -> Result<String, String> {
        self.ws();
        let start = self.at;
        if !self.eat(b'"') {
            return Err(self.invalid());
        }
        while let Some(&b) = self.raw.get(self.at) {
            self.at += 1;
            match b {
                b'\\' => self.at += 1,
                b'"' => {
                    return serde_json::from_slice(&self.raw[start..self.at])
                        .map_err(|_| self.invalid())
                }
                _ => {}
            }
        }
        Err(self.invalid())
    }
    fn value(&mut self, depth: usize) -> Result<Value, String> {
        if depth > 128 {
            return Err("JSON nesting exceeds 128".into());
        }
        self.ws();
        if self.eat(b'{') {
            let mut out = Map::new();
            if self.eat(b'}') {
                return Ok(Value::Object(out));
            }
            loop {
                let key = self.string()?;
                if out.contains_key(&key) {
                    return Err("Duplicate JSON key".into());
                }
                if !self.eat(b':') {
                    return Err(self.invalid());
                }
                out.insert(key, self.value(depth + 1)?);
                if self.eat(b'}') {
                    break;
                }
                if !self.eat(b',') {
                    return Err(self.invalid());
                }
            }
            return Ok(Value::Object(out));
        }
        if self.eat(b'[') {
            let mut out = vec![];
            if self.eat(b']') {
                return Ok(Value::Array(out));
            }
            loop {
                out.push(self.value(depth + 1)?);
                if self.eat(b']') {
                    break;
                }
                if !self.eat(b',') {
                    return Err(self.invalid());
                }
            }
            return Ok(Value::Array(out));
        }
        if self.raw.get(self.at) == Some(&b'"') {
            return self.string().map(Value::String);
        }
        let start = self.at;
        while let Some(b) = self.raw.get(self.at) {
            if matches!(b, b' ' | b'\t' | b'\r' | b'\n' | b',' | b'}' | b']') {
                break;
            }
            self.at += 1
        }
        if self.at == start {
            return Err(self.invalid());
        }
        serde_json::from_slice(&self.raw[start..self.at]).map_err(|_| self.invalid())
    }
}
