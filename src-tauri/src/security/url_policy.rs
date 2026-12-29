use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

use url::{Host, Url};

use crate::utils::{Result, VortexError};

pub const MAX_URL_LENGTH: usize = 8192;
pub const MAX_REDIRECTS: usize = 10;

/// Parses and validates a download URL.
///
/// Only absolute `http` and `https` URLs with a host are accepted. Embedded
/// credentials are rejected so they never end up in the database or logs.
pub fn validate_download_url(raw: &str) -> Result<Url> {
    let raw = raw.trim();
    if raw.is_empty() {
        return Err(VortexError::InvalidUrl("the address is empty".into()));
    }
    if raw.len() > MAX_URL_LENGTH {
        return Err(VortexError::InvalidUrl("the address is too long".into()));
    }
    if raw.chars().any(char::is_control) {
        return Err(VortexError::InvalidUrl(
            "the address contains control characters".into(),
        ));
    }
    let url = Url::parse(raw).map_err(|e| VortexError::InvalidUrl(e.to_string()))?;
    check_url(&url)?;
    Ok(url)
}

fn check_url(url: &Url) -> Result<()> {
    match url.scheme() {
        "http" | "https" => {}
        other => {
            return Err(VortexError::InvalidUrl(format!(
                "unsupported scheme `{other}`; use http or https"
            )));
        }
    }
    if url.host().is_none() {
        return Err(VortexError::InvalidUrl("the address has no host".into()));
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Err(VortexError::InvalidUrl(
            "addresses containing a username or password are not allowed".into(),
        ));
    }
    Ok(())
}

/// Validates one redirect hop from `from` to `to`.
///
/// Rejects unsupported schemes, credentials, HTTPS downgrades and jumps from
/// a public host into a private or loopback network.
pub fn validate_redirect(from: &Url, to: &Url, hops: usize) -> Result<()> {
    if hops >= MAX_REDIRECTS {
        return Err(VortexError::Redirect("too many redirects".into()));
    }
    check_url(to).map_err(|e| VortexError::Redirect(e.to_string()))?;
    if from.scheme() == "https" && to.scheme() == "http" {
        return Err(VortexError::Redirect(
            "refusing to downgrade from https to http".into(),
        ));
    }
    if !is_private_host(from) && is_private_host(to) {
        return Err(VortexError::Redirect(
            "refusing a redirect into a private network".into(),
        ));
    }
    Ok(())
}

/// Whether the URL host is a literal private address or a local hostname.
pub fn is_private_host(url: &Url) -> bool {
    match url.host() {
        Some(Host::Ipv4(ip)) => is_private_ip(IpAddr::V4(ip)),
        Some(Host::Ipv6(ip)) => is_private_ip(IpAddr::V6(ip)),
        Some(Host::Domain(domain)) => {
            let d = domain.trim_end_matches('.').to_ascii_lowercase();
            d == "localhost"
                || d.ends_with(".localhost")
                || d.ends_with(".local")
                || d.ends_with(".internal")
        }
        None => true,
    }
}

pub fn is_private_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => is_private_v4(v4),
        IpAddr::V6(v6) => is_private_v6(v6),
    }
}

fn is_private_v4(ip: Ipv4Addr) -> bool {
    let [a, b, ..] = ip.octets();
    ip.is_private()
        || ip.is_loopback()
        || ip.is_link_local()
        || ip.is_unspecified()
        || ip.is_broadcast()
        || ip.is_multicast()
        || a == 0
        || (a == 100 && (64..128).contains(&b))
}

fn is_private_v6(ip: Ipv6Addr) -> bool {
    if let Some(v4) = ip.to_ipv4_mapped() {
        return is_private_v4(v4);
    }
    let first = ip.segments()[0];
    ip.is_loopback()
        || ip.is_unspecified()
        || ip.is_multicast()
        || (first & 0xfe00) == 0xfc00
        || (first & 0xffc0) == 0xfe80
}

#[cfg(test)]
mod tests {
    use super::*;

    fn u(s: &str) -> Url {
        Url::parse(s).unwrap()
    }

    #[test]
    fn accepts_http_and_https() {
        assert!(validate_download_url("https://example.com/a.zip").is_ok());
        assert!(validate_download_url("  http://example.com/a.zip ").is_ok());
    }

    #[test]
    fn rejects_unsafe_urls() {
        for bad in [
            "",
            "file:///etc/passwd",
            "javascript:alert(1)",
            "ftp://example.com/x",
            "https://user:pass@example.com/x",
            "not a url",
        ] {
            assert!(validate_download_url(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn redirect_policy() {
        let from = u("https://example.com/a");
        assert!(validate_redirect(&from, &u("https://cdn.example.net/a"), 0).is_ok());
        assert!(validate_redirect(&from, &u("http://example.com/a"), 0).is_err());
        assert!(validate_redirect(&from, &u("https://127.0.0.1/a"), 0).is_err());
        assert!(validate_redirect(&from, &u("https://[::1]/a"), 0).is_err());
        assert!(validate_redirect(&from, &u("https://169.254.169.254/"), 0).is_err());
        assert!(validate_redirect(&from, &u("file:///etc/passwd"), 0).is_err());
        assert!(validate_redirect(&from, &u("https://example.com/b"), MAX_REDIRECTS).is_err());
    }
}
