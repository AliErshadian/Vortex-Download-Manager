//! Detects file types from content signatures and MIME types.

use std::io::Read;
use std::path::Path;

const SIGNATURES: &[(&[u8], usize, &str)] = &[
    (b"%PDF", 0, "pdf"),
    (b"\x89PNG\r\n\x1a\n", 0, "png"),
    (b"\xff\xd8\xff", 0, "jpg"),
    (b"GIF8", 0, "gif"),
    (b"PK\x03\x04", 0, "zip"),
    (b"Rar!\x1a\x07", 0, "rar"),
    (b"7z\xbc\xaf\x27\x1c", 0, "7z"),
    (b"\x1f\x8b", 0, "gz"),
    (b"\xfd7zXZ\x00", 0, "xz"),
    (b"\x1a\x45\xdf\xa3", 0, "mkv"),
    (b"ftyp", 4, "mp4"),
    (b"ID3", 0, "mp3"),
    (b"fLaC", 0, "flac"),
    (b"OggS", 0, "ogg"),
    (b"MZ", 0, "exe"),
    (b"\x7fELF", 0, "elf"),
    (b"!<arch>\ndebian", 0, "deb"),
];

/// Guesses an extension from the first bytes of a file.
pub fn sniff(head: &[u8]) -> Option<&'static str> {
    if head.len() >= 12 && &head[..4] == b"RIFF" {
        return match &head[8..12] {
            b"WEBP" => Some("webp"),
            b"WAVE" => Some("wav"),
            b"AVI " => Some("avi"),
            _ => None,
        };
    }
    SIGNATURES
        .iter()
        .find(|(sig, at, _)| head.get(*at..*at + sig.len()) == Some(*sig))
        .map(|(_, _, ext)| *ext)
}

pub fn sniff_file(path: &Path) -> Option<&'static str> {
    let mut buf = [0u8; 32];
    let mut file = std::fs::File::open(path).ok()?;
    let n = file.read(&mut buf).ok()?;
    sniff(&buf[..n])
}

/// Extension implied by a Content-Type header.
pub fn from_mime(mime: &str) -> Option<&'static str> {
    let mime = mime.split(';').next()?.trim().to_ascii_lowercase();
    Some(match mime.as_str() {
        "application/pdf" => "pdf",
        "application/zip" | "application/x-zip-compressed" => "zip",
        "application/gzip" | "application/x-gzip" => "gz",
        "application/x-7z-compressed" => "7z",
        "application/x-iso9660-image" => "iso",
        "image/png" => "png",
        "image/jpeg" => "jpg",
        "image/gif" => "gif",
        "image/webp" => "webp",
        "video/mp4" => "mp4",
        "video/webm" => "webm",
        "video/x-matroska" => "mkv",
        "audio/mpeg" => "mp3",
        "audio/flac" => "flac",
        "audio/ogg" => "ogg",
        "text/plain" => "txt",
        "text/csv" => "csv",
        "text/html" => "html",
        "application/json" => "json",
        _ => return None,
    })
}

/// Adds an extension from the MIME type when the name has none.
pub fn with_mime_extension(filename: &str, mime: Option<&str>) -> String {
    if super::filename::extension(filename).is_none()
        && let Some(ext) = mime.and_then(from_mime)
    {
        return format!("{filename}.{ext}");
    }
    filename.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_types() {
        assert_eq!(sniff(b"%PDF-1.7"), Some("pdf"));
        assert_eq!(sniff(b"\0\0\0\x18ftypmp42"), Some("mp4"));
        assert_eq!(sniff(b"RIFF\0\0\0\0WEBPVP8"), Some("webp"));
        assert_eq!(sniff(b"hello"), None);
        assert_eq!(
            with_mime_extension("report", Some("application/pdf; q=1")),
            "report.pdf"
        );
        assert_eq!(
            with_mime_extension("a.zip", Some("application/pdf")),
            "a.zip"
        );
    }
}
