//! What an embedding server is sent of a picture on the shelf. Benedict looks at the first bytes, not the extension: a
//! JPEG, PNG, GIF, BMP or WebP goes as it is, and any other format, or a file over 20 MB, through the operator's command
//! (`LIBRARY_PICTURE_CMD`), which makes a picture the server opens.
use std::path::Path;
use std::time::Duration;

type Result<T> = std::result::Result<T, String>;

const LARGE: usize = 20_000_000;

fn opened_by_the_server(b: &[u8]) -> bool {
    b.starts_with(b"\x89PNG\r\n\x1a\n")
        || b.starts_with(&[0xFF, 0xD8, 0xFF])
        || b.starts_with(b"GIF87a")
        || b.starts_with(b"GIF89a")
        // A BMP names the size of its second header; the two letters alone also begin ordinary text.
        || (b.len() >= 18 && b.starts_with(b"BM") && matches!(u32::from_le_bytes([b[14], b[15], b[16], b[17]]), 12 | 40 | 52 | 56 | 64 | 108 | 124))
        || (b.len() >= 12 && b.starts_with(b"RIFF") && &b[8..12] == b"WEBP")
}

/// The bytes to send. `LIBRARY_PICTURE_CMD` is a command line as for LIBRARY_WEB_CMD; its last two arguments are the
/// picture's file and the file to write, and it may take `LIBRARY_PICTURE_TIMEOUT` seconds (default 120).
pub(crate) fn prepared(bytes: Vec<u8>, name: &str) -> Result<Vec<u8>> {
    if opened_by_the_server(&bytes) && bytes.len() <= LARGE {
        return Ok(bytes);
    }
    let line = std::env::var("LIBRARY_PICTURE_CMD")
        .ok()
        .filter(|c| !c.trim().is_empty())
        .ok_or("no LIBRARY_PICTURE_CMD to convert this format")?;
    // An Illustrator file is a PDF inside, and a converter that goes by the extension opens it only as one.
    let ext = if bytes.starts_with(b"%PDF") {
        "pdf"
    } else {
        Path::new(name)
            .extension()
            .and_then(|e| e.to_str())
            .filter(|e| e.chars().all(|c| c.is_ascii_alphanumeric()))
            .unwrap_or("bin")
    };
    let dir = tempfile::tempdir().map_err(|e| e.to_string())?;
    let (from, to) = (dir.path().join(format!("picture.{ext}")), dir.path().join("converted"));
    std::fs::write(&from, bytes).map_err(|e| e.to_string())?;
    let (mut command, _) = crate::command_line(&line)?;
    command.arg(&from).arg(&to);
    let wait = Duration::from_secs(crate::local::seconds("LIBRARY_PICTURE_TIMEOUT", 120)?);
    let (status, _) = crate::shelf::run_reader(&mut command, Some(wait))?;
    let made = std::fs::read(&to).unwrap_or_default();
    if !status.success() || made.is_empty() {
        return Err("LIBRARY_PICTURE_CMD made no picture".into());
    }
    Ok(made)
}

pub(crate) fn base64(data: &[u8]) -> String {
    const DIGITS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for c in data.chunks(3) {
        let n = u32::from(c[0]) << 16 | u32::from(*c.get(1).unwrap_or(&0)) << 8 | u32::from(*c.get(2).unwrap_or(&0));
        for i in 0..4 {
            out.push(if i <= c.len() { DIGITS[(n >> (18 - 6 * i) & 63) as usize] as char } else { '=' });
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_pads_as_the_standard_does() {
        for (from, to) in [("", ""), ("f", "Zg=="), ("fo", "Zm8="), ("foo", "Zm9v"), ("foobar", "Zm9vYmFy")] {
            assert_eq!(base64(from.as_bytes()), to);
        }
        assert_eq!(base64(&[0xFB, 0xFF, 0xBF]), "+/+/");
    }

    #[test]
    fn the_content_decides_not_the_extension() {
        assert!(opened_by_the_server(&[0xFF, 0xD8, 0xFF, 0xE0]));
        assert!(opened_by_the_server(b"RIFF\0\0\0\0WEBPVP8 "));
        assert!(!opened_by_the_server(b"%PDF-1.7"));
        assert!(!opened_by_the_server(b"BMW price list, 2026"));
        assert!(!opened_by_the_server(b""));
    }
}
