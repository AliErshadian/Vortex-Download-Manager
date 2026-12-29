use url::Url;

const SENSITIVE_HEADERS: &[&str] = &[
    "authorization",
    "proxy-authorization",
    "cookie",
    "set-cookie",
    "x-api-key",
    "x-auth-token",
    "x-amz-security-token",
];

/// Renders a URL for logs without credentials, query string or fragment.
pub fn redact_url(url: &Url) -> String {
    let mut clean = url.clone();
    let _ = clean.set_username("");
    let _ = clean.set_password(None);
    clean.set_fragment(None);
    let had_query = clean.query().is_some();
    clean.set_query(None);
    if had_query {
        format!("{clean}?[redacted]")
    } else {
        clean.to_string()
    }
}

pub fn is_sensitive_header(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    SENSITIVE_HEADERS.contains(&name.as_str())
        || name.contains("token")
        || name.contains("secret")
        || name.contains("api-key")
}

/// Returns a log-safe representation of a header value.
pub fn redact_header<'a>(name: &str, value: &'a str) -> &'a str {
    if is_sensitive_header(name) {
        "[redacted]"
    } else {
        value
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strips_secrets_from_urls() {
        let url = Url::parse("https://bob:pw@example.com/file?token=abc#x").unwrap();
        let out = redact_url(&url);
        assert_eq!(out, "https://example.com/file?[redacted]");
    }

    #[test]
    fn hides_auth_headers() {
        assert_eq!(redact_header("Authorization", "Bearer x"), "[redacted]");
        assert_eq!(redact_header("X-Session-Token", "x"), "[redacted]");
        assert_eq!(redact_header("Accept", "*/*"), "*/*");
    }
}
