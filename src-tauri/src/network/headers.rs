use std::collections::BTreeMap;

use reqwest::header::{HeaderMap, HeaderName, HeaderValue};

use crate::security::redact::is_sensitive_header;
use crate::utils::{Result, VortexError};

/// Headers the engine manages itself and callers may not override.
const MANAGED: &[&str] = &[
    "host",
    "range",
    "content-length",
    "connection",
    "transfer-encoding",
    "if-range",
];

/// Validates user-supplied request headers.
pub fn build_headers(headers: &BTreeMap<String, String>) -> Result<HeaderMap> {
    let mut map = HeaderMap::new();
    for (name, value) in headers {
        let name = HeaderName::from_bytes(name.as_bytes())
            .map_err(|_| VortexError::InvalidInput(format!("invalid header name `{name}`")))?;
        if MANAGED.contains(&name.as_str()) {
            return Err(VortexError::InvalidInput(format!(
                "header `{name}` is managed by VORTEX"
            )));
        }
        let mut value = HeaderValue::from_str(value)
            .map_err(|_| VortexError::InvalidInput(format!("invalid value for header `{name}`")))?;
        value.set_sensitive(is_sensitive_header(name.as_str()));
        map.insert(name, value);
    }
    Ok(map)
}

/// Headers safe to persist in plain text.
pub fn persistable_headers(headers: &BTreeMap<String, String>) -> BTreeMap<String, String> {
    headers
        .iter()
        .filter(|(name, _)| !is_sensitive_header(name))
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect()
}

/// Extracts a filename from a Content-Disposition header.
pub fn content_disposition_filename(value: &str) -> Option<String> {
    let mut plain = None;
    for part in value.split(';').map(str::trim) {
        let Some((key, val)) = part.split_once('=') else {
            continue;
        };
        let key = key.trim().to_ascii_lowercase();
        let val = val.trim();
        if key == "filename*" {
            if let Some((_, encoded)) = val.split_once("''") {
                let decoded = percent_decode(encoded.trim_matches('"'));
                if !decoded.is_empty() {
                    return Some(decoded);
                }
            }
        } else if key == "filename" {
            let v = val.trim_matches('"');
            if !v.is_empty() {
                plain = Some(v.to_string());
            }
        }
    }
    plain
}

/// Strictly checks a 206 response against the requested range.
pub fn validate_range_response(
    headers: &HeaderMap,
    start: u64,
    end: u64,
    total: u64,
    etag: Option<&str>,
    last_modified: Option<&str>,
) -> Result<()> {
    use reqwest::header;
    let invalid = |why: &str| VortexError::InvalidRange(why.to_string());
    let get = |name: header::HeaderName| headers.get(name).and_then(|v| v.to_str().ok());
    if get(header::CONTENT_ENCODING).is_some_and(|e| !e.eq_ignore_ascii_case("identity")) {
        return Err(invalid("encoded response"));
    }
    if get(header::CONTENT_TYPE).is_some_and(|t| t.to_ascii_lowercase().starts_with("multipart/")) {
        return Err(invalid("multipart response"));
    }
    let (got_start, got_end, got_total) = get(header::CONTENT_RANGE)
        .and_then(parse_content_range)
        .ok_or_else(|| invalid("missing or malformed Content-Range"))?;
    if got_total != Some(total) {
        return Err(invalid("file size changed"));
    }
    if got_start != start || got_end != end {
        return Err(invalid("unexpected byte range"));
    }
    if let Some(len) = get(header::CONTENT_LENGTH)
        && len.parse::<u64>().ok() != Some(end - start + 1)
    {
        return Err(invalid("Content-Length does not match Content-Range"));
    }
    if let (Some(want), Some(got)) = (etag, get(header::ETAG))
        && want != got
    {
        return Err(invalid("ETag changed"));
    }
    if etag.is_none_or(|e| e.starts_with("W/"))
        && let (Some(want), Some(got)) = (last_modified, get(header::LAST_MODIFIED))
        && want != got
    {
        return Err(invalid("Last-Modified changed"));
    }
    Ok(())
}

/// Parses `bytes start-end/total` into (start, end, total).
pub fn parse_content_range(value: &str) -> Option<(u64, u64, Option<u64>)> {
    let rest = value.trim().strip_prefix("bytes ")?;
    let (range, total) = rest.split_once('/')?;
    let (start, end) = range.split_once('-')?;
    let num = |v: &str| {
        (!v.is_empty() && v.bytes().all(|b| b.is_ascii_digit()))
            .then(|| v.parse::<u64>().ok())
            .flatten()
    };
    let (start, end) = (num(start)?, num(end)?);
    if end < start {
        return None;
    }
    let total = if total == "*" {
        None
    } else {
        Some(num(total)?)
    };
    if total.is_some_and(|t| end >= t) {
        return None;
    }
    Some((start, end, total))
}

pub fn percent_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && bytes[i + 1..i + 3].iter().all(u8::is_ascii_hexdigit)
            && let Ok(hex) = std::str::from_utf8(&bytes[i + 1..i + 3])
            && let Ok(b) = u8::from_str_radix(hex, 16)
        {
            out.push(b);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_disposition() {
        assert_eq!(
            content_disposition_filename("attachment; filename=\"a b.zip\"").as_deref(),
            Some("a b.zip")
        );
        assert_eq!(
            content_disposition_filename("attachment; filename=x; filename*=UTF-8''caf%C3%A9.txt")
                .as_deref(),
            Some("café.txt")
        );
        assert_eq!(content_disposition_filename("inline"), None);
    }

    #[test]
    fn parses_ranges() {
        assert_eq!(
            parse_content_range("bytes 0-99/100"),
            Some((0, 99, Some(100)))
        );
        assert_eq!(parse_content_range("bytes 5-9/*"), Some((5, 9, None)));
        assert_eq!(parse_content_range("bytes 9-5/100"), None);
        assert_eq!(parse_content_range("bytes 0-100/100"), None);
    }

    #[test]
    fn validates_range_responses() {
        use reqwest::header;
        let make = |range: &str, len: &str, etag: &str| {
            let mut h = HeaderMap::new();
            h.insert(header::CONTENT_RANGE, HeaderValue::from_str(range).unwrap());
            h.insert(header::CONTENT_LENGTH, HeaderValue::from_str(len).unwrap());
            h.insert(header::ETAG, HeaderValue::from_str(etag).unwrap());
            h
        };
        let check = |h: &HeaderMap| validate_range_response(h, 10, 19, 100, Some("\"a\""), None);
        assert!(check(&make("bytes 10-19/100", "10", "\"a\"")).is_ok());
        assert!(check(&make("bytes 11-19/100", "9", "\"a\"")).is_err());
        assert!(check(&make("bytes 10-18/100", "9", "\"a\"")).is_err());
        assert!(check(&make("bytes 10-19/101", "10", "\"a\"")).is_err());
        assert!(check(&make("bytes 10-19/*", "10", "\"a\"")).is_err());
        assert!(check(&make("bytes 10-19/100", "11", "\"a\"")).is_err());
        assert!(check(&make("bytes 10-19/100", "10", "\"b\"")).is_err());
        assert!(check(&make("bytes +10-19/100", "10", "\"a\"")).is_err());
        let mut h = make("bytes 10-19/100", "10", "\"a\"");
        h.insert(header::CONTENT_ENCODING, HeaderValue::from_static("gzip"));
        assert!(check(&h).is_err());
    }

    #[test]
    fn validates_headers() {
        let mut h = BTreeMap::new();
        h.insert("Authorization".into(), "Bearer x".into());
        h.insert("Referer".into(), "https://example.com".into());
        assert!(build_headers(&h).unwrap()["authorization"].is_sensitive());
        assert_eq!(persistable_headers(&h).len(), 1);
        h.insert("Range".into(), "bytes=0-".into());
        assert!(build_headers(&h).is_err());
    }
}
