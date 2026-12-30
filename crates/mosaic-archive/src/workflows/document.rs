//! Only these fixed document types can be handed to external applications. Names from an
//! archive are labels, never commands, launcher files or local working-copy names.
use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DocumentType {
    pub extension: &'static str,
    pub mime: &'static str,
}
pub fn document_type(name: &str, data: &[u8]) -> io::Result<DocumentType> {
    let ext = Path::new(name)
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    let zip = data.starts_with(b"PK\x03\x04");
    let (extension, mime) = match ext.as_str() {
        "png" if data.starts_with(b"\x89PNG\r\n\x1a\n") => ("png", "image/png"),
        "jpg" | "jpeg" if data.starts_with(&[0xff, 0xd8, 0xff]) => ("jpg", "image/jpeg"),
        "gif" if data.starts_with(b"GIF87a") || data.starts_with(b"GIF89a") => ("gif", "image/gif"),
        "webp" if data.starts_with(b"RIFF") && data.get(8..12) == Some(b"WEBP") => {
            ("webp", "image/webp")
        }
        "pdf" if data.starts_with(b"%PDF-") => ("pdf", "application/pdf"),
        "docx" if zip => (
            "docx",
            "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
        ),
        "xlsx" if zip => (
            "xlsx",
            "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
        ),
        "pptx" if zip => (
            "pptx",
            "application/vnd.openxmlformats-officedocument.presentationml.presentation",
        ),
        "odt" if zip => ("odt", "application/vnd.oasis.opendocument.text"),
        "ods" if zip => ("ods", "application/vnd.oasis.opendocument.spreadsheet"),
        "odp" if zip => ("odp", "application/vnd.oasis.opendocument.presentation"),
        "txt" | "md" | "log" | "ini" | "cfg" | "conf" | "toml" | "json" | "yaml" | "yml"
        | "csv" | "xml" | "rs" | "nix" | "py" | "js" | "ts" | "c" | "cc" | "h" | "cpp" | "hpp"
        | "go" | "java" | "css" | "html" | "sh" | "sql"
            if !data.contains(&0) && std::str::from_utf8(data).is_ok() =>
        {
            ("txt", "text/plain")
        }
        _ => {
            return Err(err(
                "This type is not enabled for external editing. Use the internal preview or extract it separately.",
            ));
        }
    };
    Ok(DocumentType { extension, mime })
}
