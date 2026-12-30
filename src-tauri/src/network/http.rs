use std::time::Duration;

use reqwest::header::{self, HeaderMap};
use reqwest::{Client, Method, Response, StatusCode};
use serde::Serialize;
use url::Url;
use zeroize::Zeroizing;

use super::headers::{content_disposition_filename, parse_content_range, percent_decode};
use super::proxy::ProxyConfig;
use crate::filesystem::filename::sanitize_filename;
use crate::security::redact::{is_sensitive_header, redact_url};
use crate::security::url_policy::{is_private_host, is_private_ip, validate_redirect};
use crate::utils::{Result, VortexError};

/// Metadata about a remote resource, gathered without downloading its body.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RemoteMetadata {
    pub final_url: String,
    pub filename: String,
    pub total_bytes: Option<u64>,
    pub content_type: Option<String>,
    pub etag: Option<String>,
    pub last_modified: Option<String>,
    pub accept_ranges: bool,
}

/// Connection and inactivity timeouts.
#[derive(Debug, Clone, Copy)]
pub struct Timeouts {
    pub connect: Duration,
    /// Maximum time without receiving data before the connection is dropped.
    pub read: Duration,
}

impl Default for Timeouts {
    fn default() -> Self {
        Self {
            connect: Duration::from_secs(15),
            read: Duration::from_secs(30),
        }
    }
}

/// Shared HTTP client. Redirects are followed manually so every hop passes
/// the redirect policy and credentials never cross origins.
#[derive(Clone)]
pub struct HttpClient {
    client: Client,
    proxied: bool,
}

impl HttpClient {
    pub fn new(
        proxy: Option<&ProxyConfig>,
        proxy_password: Option<&Zeroizing<String>>,
    ) -> Result<Self> {
        Self::with_user_agent(proxy, proxy_password, "")
    }

    pub fn with_user_agent(
        proxy: Option<&ProxyConfig>,
        proxy_password: Option<&Zeroizing<String>>,
        user_agent: &str,
    ) -> Result<Self> {
        Self::with_options(proxy, proxy_password, user_agent, Timeouts::default())
    }

    pub fn with_options(
        proxy: Option<&ProxyConfig>,
        proxy_password: Option<&Zeroizing<String>>,
        user_agent: &str,
        timeouts: Timeouts,
    ) -> Result<Self> {
        let agent = if user_agent.is_empty() {
            concat!("VORTEX/", env!("CARGO_PKG_VERSION"))
        } else {
            user_agent
        };
        let mut builder = Client::builder()
            .user_agent(agent)
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(timeouts.connect)
            .read_timeout(timeouts.read)
            .pool_max_idle_per_host(32)
            .tcp_keepalive(Duration::from_secs(60))
            .tcp_nodelay(true)
            // One TCP connection per range. HTTP/2 would multiplex ranges onto a
            // single connection, and this client then reads the body in 8 KiB chunks.
            .http1_only();
        if let Some(proxy) = proxy {
            builder = builder.proxy(proxy.to_reqwest(proxy_password)?);
        }
        let client = builder.build().map_err(network_error)?;
        let system_proxy = [
            "HTTPS_PROXY",
            "https_proxy",
            "HTTP_PROXY",
            "http_proxy",
            "ALL_PROXY",
            "all_proxy",
        ]
        .iter()
        .any(|k| std::env::var_os(k).is_some_and(|v| !v.is_empty()));
        Ok(Self {
            client,
            proxied: proxy.is_some() || system_proxy,
        })
    }

    /// Sends a request, following validated redirects.
    pub async fn send(&self, method: Method, url: &Url, headers: &HeaderMap) -> Result<Response> {
        let mut current = url.clone();
        let mut method = method;
        let mut headers = headers.clone();
        let mut hops = 0;
        loop {
            tracing::debug!(url = %redact_url(&current), %method, "http request");
            let response = self
                .client
                .request(method.clone(), current.clone())
                .headers(headers.clone())
                .send()
                .await
                .map_err(network_error)?;
            let status = response.status();
            if !status.is_redirection() || status == StatusCode::NOT_MODIFIED {
                return Ok(response);
            }
            let location = response
                .headers()
                .get(header::LOCATION)
                .and_then(|v| v.to_str().ok())
                .ok_or_else(|| VortexError::Redirect("missing Location header".into()))?;
            let next = current
                .join(location)
                .map_err(|_| VortexError::Redirect("invalid Location header".into()))?;
            validate_redirect(&current, &next, hops)?;
            if !self.proxied && !is_private_host(url) {
                ensure_public_resolution(&next).await?;
            }
            if next.origin() != current.origin() {
                let sensitive: Vec<_> = headers
                    .keys()
                    .filter(|k| is_sensitive_header(k.as_str()))
                    .cloned()
                    .collect();
                for key in sensitive {
                    headers.remove(key);
                }
            }
            if status == StatusCode::SEE_OTHER && method != Method::HEAD {
                method = Method::GET;
            }
            current = next;
            hops += 1;
        }
    }

    /// Inspects a remote resource with HEAD, falling back to a one-byte range
    /// request when the server does not support HEAD.
    pub async fn probe(&self, url: &Url, headers: &HeaderMap) -> Result<RemoteMetadata> {
        let response = self.send(Method::HEAD, url, headers).await?;
        let status = response.status();
        if status.is_success() {
            let mut meta = metadata_from(&response);
            // Some servers support ranges without advertising it.
            if !response.headers().contains_key(header::ACCEPT_RANGES)
                && meta.total_bytes.is_some_and(|t| t > 0)
                && (meta.etag.is_some() || meta.last_modified.is_some())
            {
                let mut ranged = headers.clone();
                ranged.insert(header::RANGE, header::HeaderValue::from_static("bytes=0-0"));
                ranged.insert(
                    header::ACCEPT_ENCODING,
                    header::HeaderValue::from_static("identity"),
                );
                if let Ok(probe) = self.send(Method::GET, url, &ranged).await
                    && probe.status() == StatusCode::PARTIAL_CONTENT
                    && let Some(total) = meta.total_bytes
                    && super::headers::validate_range_response(
                        probe.headers(),
                        0,
                        0,
                        total,
                        meta.etag.as_deref(),
                        meta.last_modified.as_deref(),
                    )
                    .is_ok()
                {
                    meta.accept_ranges = true;
                }
            }
            return Ok(meta);
        }
        if !matches!(status.as_u16(), 400 | 403 | 404 | 405 | 501) {
            return Err(VortexError::HttpStatus(status.as_u16()));
        }
        let mut ranged = headers.clone();
        ranged.insert(header::RANGE, header::HeaderValue::from_static("bytes=0-0"));
        let response = self.send(Method::GET, url, &ranged).await?;
        if !response.status().is_success() {
            return Err(VortexError::HttpStatus(response.status().as_u16()));
        }
        Ok(metadata_from(&response))
    }
}

pub fn metadata_from(response: &Response) -> RemoteMetadata {
    let h = response.headers();
    let get =
        |name: header::HeaderName| h.get(name).and_then(|v| v.to_str().ok()).map(str::to_owned);
    let partial = response.status() == StatusCode::PARTIAL_CONTENT;
    let total_bytes = if partial {
        get(header::CONTENT_RANGE)
            .and_then(|v| parse_content_range(&v))
            .and_then(|(_, _, total)| total)
    } else {
        get(header::CONTENT_LENGTH).and_then(|v| v.parse().ok())
    };
    let accept_ranges =
        partial || get(header::ACCEPT_RANGES).is_some_and(|v| v.eq_ignore_ascii_case("bytes"));
    let filename = get(header::CONTENT_DISPOSITION)
        .and_then(|v| content_disposition_filename(&v))
        .map(|name| sanitize_filename(&name))
        .unwrap_or_else(|| filename_from_url(response.url()));
    RemoteMetadata {
        final_url: response.url().to_string(),
        filename,
        total_bytes,
        content_type: get(header::CONTENT_TYPE),
        etag: get(header::ETAG),
        last_modified: get(header::LAST_MODIFIED),
        accept_ranges,
    }
}

pub fn filename_from_url(url: &Url) -> String {
    let last = url
        .path_segments()
        .and_then(|mut s| s.rfind(|seg| !seg.is_empty()))
        .unwrap_or("");
    sanitize_filename(&percent_decode(last))
}

async fn ensure_public_resolution(url: &Url) -> Result<()> {
    let host = url.host_str().unwrap_or_default().trim_matches(['[', ']']);
    let port = url.port_or_known_default().unwrap_or(443);
    let addrs = tokio::net::lookup_host((host, port))
        .await
        .map_err(|_| VortexError::Network("could not resolve redirect host".into()))?;
    for addr in addrs {
        if is_private_ip(addr.ip()) {
            return Err(VortexError::Redirect(
                "refusing a redirect into a private network".into(),
            ));
        }
    }
    Ok(())
}

pub fn network_error(err: reqwest::Error) -> VortexError {
    let kind = if err.is_timeout() {
        "the request timed out"
    } else if err.is_connect() {
        "could not connect to the server"
    } else if err.is_body() || err.is_decode() {
        "the connection was interrupted"
    } else {
        "the request failed"
    };
    tracing::debug!(error = %err.without_url(), "http failure");
    VortexError::Network(kind.into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    async fn serve(responses: Vec<&'static str>) -> Url {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            for response in responses {
                let (mut socket, _) = listener.accept().await.unwrap();
                let mut buf = [0u8; 2048];
                let _ = socket.read(&mut buf).await;
                socket.write_all(response.as_bytes()).await.unwrap();
                let _ = socket.shutdown().await;
            }
        });
        Url::parse(&format!("http://{addr}/start")).unwrap()
    }

    #[tokio::test]
    async fn probes_through_redirect() {
        let url = serve(vec![
            "HTTP/1.1 302 Found\r\nLocation: /files/app%20one.zip\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
            "HTTP/1.1 200 OK\r\nContent-Length: 4096\r\nAccept-Ranges: bytes\r\nETag: \"abc\"\r\nConnection: close\r\n\r\n",
        ])
        .await;
        let client = HttpClient::new(None, None).unwrap();
        let meta = client.probe(&url, &HeaderMap::new()).await.unwrap();
        assert_eq!(meta.filename, "app one.zip");
        assert_eq!(meta.total_bytes, Some(4096));
        assert!(meta.accept_ranges);
        assert_eq!(meta.etag.as_deref(), Some("\"abc\""));
    }

    #[tokio::test]
    async fn rejects_unsafe_redirect() {
        let url = serve(vec![
            "HTTP/1.1 302 Found\r\nLocation: file:///etc/passwd\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
        ])
        .await;
        let client = HttpClient::new(None, None).unwrap();
        let err = client.probe(&url, &HeaderMap::new()).await.unwrap_err();
        assert!(matches!(err, VortexError::Redirect(_)));
    }
}
