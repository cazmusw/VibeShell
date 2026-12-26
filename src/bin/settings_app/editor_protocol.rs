//! Bounded newline-delimited replies; all successful state claims require a final frame.
use serde_json::Value;
use std::io::BufRead;
pub(super) fn read(
    mut output: impl BufRead,
    limit: usize,
    mut stage: impl FnMut(String),
) -> Result<Value, String> {
    let mut frame = Vec::new();
    let mut final_reply = None;
    loop {
        let buf = output.fill_buf().map_err(|e| e.to_string())?;
        if buf.is_empty() && frame.is_empty() {
            break;
        }
        let n = buf.iter().position(|b| *b == b'\n');
        let at = n.unwrap_or(buf.len());
        if frame.len().saturating_add(at) > limit {
            return Err("Helper reply exceeds the protocol limit".into());
        }
        frame.extend_from_slice(&buf[..at]);
        let complete = n.is_some() || buf.is_empty();
        output.consume(at + usize::from(n.is_some()));
        if !complete {
            continue;
        }
        let value: Value = serde_json::from_slice(&frame).map_err(|_| "Invalid helper reply")?;
        frame.clear();
        if final_reply.is_some() {
            return Err("Data after final helper reply".into());
        }
        if let Some(ok) = value.get("ok").and_then(Value::as_bool) {
            final_reply = Some(if ok {
                value
                    .get("result")
                    .cloned()
                    .ok_or_else(|| "Missing helper result".to_string())
            } else {
                Err(value
                    .get("error")
                    .and_then(Value::as_str)
                    .unwrap_or("Configuration helper failed")
                    .to_string())
            });
        } else if let Some(s) = value.get("stage").and_then(Value::as_str) {
            stage(s.to_owned());
        } else {
            return Err("Unrecognized helper reply".into());
        }
    }
    final_reply.ok_or_else(|| "Missing final helper reply".to_string())?
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::BufReader;
    #[test]
    fn stages_and_final_across_split_utf8_frames() {
        let data = br#"{"stage":"build"}
{"ok":true,"result":{"path":"hosts/nixos"}}
"#;
        let mut stages = vec![];
        let r = read(BufReader::with_capacity(2, &data[..]), 200, |s| {
            stages.push(s)
        })
        .unwrap();
        assert_eq!(stages, ["build"]);
        assert_eq!(r["path"], "hosts/nixos");
        let text = "{\"ok\":true,\"result\":\"Готово\"}";
        assert_eq!(
            read(BufReader::with_capacity(1, text.as_bytes()), 80, |_| {}).unwrap(),
            "Готово"
        );
    }
    #[test]
    fn no_partial_or_double_success_or_excessive_frame() {
        for data in [
            "",
            "not-json",
            "{\"ok\":true}",
            "{\"stage\":\"build\"}",
            "{\"ok\":true,\"result\":1}\n{\"stage\":\"activate\"}",
        ] {
            assert!(read(data.as_bytes(), 256, |_| {}).is_err());
        }
        assert!(
            read(
                br#"{"ok":true,"result":"unbounded"}"#.as_slice(),
                12,
                |_| {}
            )
            .is_err()
        );
        assert_eq!(
            read(br#"{"ok":false,"error":"denied"}"#.as_slice(), 80, |_| {}).unwrap_err(),
            "denied"
        );
    }
}
