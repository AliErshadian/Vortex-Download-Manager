//! Local bridge for future Chrome, Firefox and Edge extensions.
//!
//! The bridge listens on 127.0.0.1 only and is off by default. Every request
//! must carry the pairing token, come from a browser-extension origin and use
//! the loopback host name. See `docs/browser-integration.md`.

use std::collections::{HashMap, VecDeque};
use std::net::SocketAddr;
use std::sync::{Arc, Mutex, Weak};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::Semaphore;
use tokio::task::JoinHandle;
use zeroize::Zeroizing;

use crate::config::AppSettings;
use crate::config::settings::BROWSER_TOKEN_KEY;
use crate::engine::manager::{AddDownload, DownloadManager, ManagerState};
use crate::security::url_policy::validate_download_url;
use crate::utils::time::now_ms;
use crate::utils::{Result, VortexError};

const MAX_HEADER_BYTES: usize = 16 * 1024;
const MAX_BODY_BYTES: usize = 64 * 1024;
const MAX_PENDING: usize = 20;
const RATE_LIMIT: usize = 30;
const RATE_WINDOW: Duration = Duration::from_secs(60);

/// Payload an extension sends to `POST /v1/downloads`.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ExtensionDownload {
    pub url: String,
    pub filename: Option<String>,
    pub referer: Option<String>,
    pub cookies: Option<String>,
}

/// A request waiting for the user's approval. Secrets stay in the backend.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PendingRequest {
    pub id: String,
    pub url: String,
    pub filename: Option<String>,
    pub referer: Option<String>,
    pub has_cookies: bool,
    pub origin: String,
    pub received_at: i64,
}

struct Pending {
    view: PendingRequest,
    payload: ExtensionDownload,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BridgeStatus {
    pub running: bool,
    pub address: Option<String>,
    pub pending: usize,
}

struct Running {
    addr: SocketAddr,
    task: JoinHandle<()>,
}

#[derive(Default)]
struct Shared {
    token: Mutex<Zeroizing<String>>,
    pending: Mutex<VecDeque<Pending>>,
    recent: Mutex<VecDeque<Instant>>,
}

#[derive(Default)]
pub struct BrowserBridge {
    running: tokio::sync::Mutex<Option<Running>>,
    shared: Arc<Shared>,
}

impl BrowserBridge {
    pub async fn stop(&self) {
        if let Some(r) = self.running.lock().await.take() {
            r.task.abort();
            let _ = r.task.await;
        }
        self.shared
            .pending
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clear();
    }

    pub async fn status(&self) -> BridgeStatus {
        let running = self.running.lock().await;
        BridgeStatus {
            running: running.is_some(),
            address: running.as_ref().map(|r| format!("http://{}", r.addr)),
            pending: self
                .shared
                .pending
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .len(),
        }
    }
}

fn new_token() -> Zeroizing<String> {
    use aes_gcm::aead::{OsRng, rand_core::RngCore};
    let mut bytes = Zeroizing::new([0u8; 32]);
    OsRng.fill_bytes(bytes.as_mut());
    Zeroizing::new(hex::encode(bytes.as_ref()))
}

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

/// Accepts only browser-extension origins.
pub fn is_extension_origin(origin: &str) -> bool {
    ["chrome-extension://", "moz-extension://", "extension://"]
        .iter()
        .any(|scheme| {
            origin.strip_prefix(scheme).is_some_and(|id| {
                !id.is_empty()
                    && id.len() <= 64
                    && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
            })
        })
}

impl DownloadManager {
    pub(crate) async fn apply_browser_settings(&self, settings: &AppSettings) -> Result<()> {
        let bridge = self.browser();
        if !settings.browser_integration {
            bridge.stop().await;
            return Ok(());
        }
        let token = match self.load_secret(BROWSER_TOKEN_KEY).await? {
            Some(t) => t,
            None => {
                let t = new_token();
                self.store_secret(BROWSER_TOKEN_KEY, &t).await?;
                t
            }
        };
        *bridge
            .shared
            .token
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = token;

        let mut running = bridge.running.lock().await;
        if running
            .as_ref()
            .is_some_and(|r| r.addr.port() == settings.browser_port)
        {
            return Ok(());
        }
        let listener = TcpListener::bind(("127.0.0.1", settings.browser_port))
            .await
            .map_err(|e| {
                VortexError::InvalidState(format!(
                    "cannot use browser port {}: {e}",
                    settings.browser_port
                ))
            })?;
        if let Some(old) = running.take() {
            old.task.abort();
        }
        let addr = listener.local_addr()?;
        let task = tokio::spawn(serve(
            listener,
            addr.port(),
            self.downgrade(),
            bridge.shared.clone(),
        ));
        *running = Some(Running { addr, task });
        tracing::info!(%addr, "browser integration listening");
        Ok(())
    }

    pub async fn browser_status(&self) -> BridgeStatus {
        self.browser().status().await
    }

    /// Returns the pairing token for the user to copy into an extension.
    pub async fn browser_token(&self) -> Result<String> {
        self.load_secret(BROWSER_TOKEN_KEY)
            .await?
            .map(|t| t.to_string())
            .ok_or_else(|| VortexError::InvalidState("turn on browser integration first".into()))
    }

    pub async fn rotate_browser_token(&self) -> Result<String> {
        let token = new_token();
        self.store_secret(BROWSER_TOKEN_KEY, &token).await?;
        *self
            .browser()
            .shared
            .token
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = token.clone();
        Ok(token.to_string())
    }

    pub fn pending_browser_requests(&self) -> Vec<PendingRequest> {
        self.browser()
            .shared
            .pending
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .map(|p| p.view.clone())
            .collect()
    }

    /// Accepts or dismisses a pending extension request.
    pub async fn resolve_browser_request(&self, id: &str, accept: bool) -> Result<()> {
        let pending = {
            let mut queue = self
                .browser()
                .shared
                .pending
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            let index = queue
                .iter()
                .position(|p| p.view.id == id)
                .ok_or_else(|| VortexError::NotFound("browser request".into()))?;
            queue.remove(index)
        };
        if let (true, Some(p)) = (accept, pending) {
            self.add_download(to_add(p.payload)).await?;
        }
        Ok(())
    }
}

fn to_add(p: ExtensionDownload) -> AddDownload {
    AddDownload {
        url: p.url,
        filename: p.filename,
        referer: p.referer,
        cookies: p.cookies,
        ..Default::default()
    }
}

async fn serve(listener: TcpListener, port: u16, manager: Weak<ManagerState>, shared: Arc<Shared>) {
    let limit = Arc::new(Semaphore::new(16));
    while let Ok((socket, peer)) = listener.accept().await {
        if !peer.ip().is_loopback() {
            continue;
        }
        let Ok(permit) = limit.clone().try_acquire_owned() else {
            continue;
        };
        let (manager, shared) = (manager.clone(), shared.clone());
        tokio::spawn(async move {
            let _permit = permit;
            let _ = tokio::time::timeout(
                Duration::from_secs(60),
                handle(socket, port, manager, shared),
            )
            .await;
        });
    }
}

struct Request {
    method: String,
    path: String,
    headers: HashMap<String, String>,
    body: Vec<u8>,
}

async fn read_request(socket: &mut TcpStream) -> std::result::Result<Request, (u16, &'static str)> {
    let mut buf = Vec::new();
    let mut tmp = [0u8; 4096];
    let head_end = loop {
        if let Some(i) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            break i;
        }
        if buf.len() > MAX_HEADER_BYTES {
            return Err((431, "headers too large"));
        }
        let n = socket
            .read(&mut tmp)
            .await
            .map_err(|_| (400, "bad request"))?;
        if n == 0 {
            return Err((400, "bad request"));
        }
        buf.extend_from_slice(&tmp[..n]);
    };
    let head = std::str::from_utf8(&buf[..head_end]).map_err(|_| (400, "bad request"))?;
    let mut lines = head.split("\r\n");
    let mut start = lines.next().unwrap_or_default().split(' ');
    let (method, path) = (
        start.next().unwrap_or_default().to_string(),
        start.next().unwrap_or_default().to_string(),
    );
    let mut headers = HashMap::new();
    for line in lines {
        let (k, v) = line.split_once(':').ok_or((400, "bad header"))?;
        headers.insert(k.trim().to_ascii_lowercase(), v.trim().to_string());
    }
    if headers.contains_key("transfer-encoding") {
        return Err((411, "content length required"));
    }
    let len: usize = match headers.get("content-length") {
        Some(v) => v.parse().map_err(|_| (400, "bad content length"))?,
        None => 0,
    };
    if len > MAX_BODY_BYTES {
        return Err((413, "body too large"));
    }
    let mut body = buf[head_end + 4..].to_vec();
    while body.len() < len {
        let n = socket
            .read(&mut tmp)
            .await
            .map_err(|_| (400, "bad request"))?;
        if n == 0 {
            return Err((400, "incomplete body"));
        }
        body.extend_from_slice(&tmp[..n]);
    }
    body.truncate(len);
    Ok(Request {
        method,
        path,
        headers,
        body,
    })
}

async fn respond(
    socket: &mut TcpStream,
    status: u16,
    body: serde_json::Value,
    origin: Option<&str>,
) {
    let body = body.to_string();
    let cors = origin
        .map(|o| {
            format!(
                "Access-Control-Allow-Origin: {o}\r\nAccess-Control-Allow-Headers: authorization, content-type\r\nAccess-Control-Allow-Methods: GET, POST\r\nVary: Origin\r\n"
            )
        })
        .unwrap_or_default();
    let head = format!(
        "HTTP/1.1 {status} {}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nCache-Control: no-store\r\nX-Content-Type-Options: nosniff\r\nConnection: close\r\n{cors}\r\n",
        if status < 400 { "OK" } else { "Error" },
        body.len()
    );
    let _ = socket.write_all(head.as_bytes()).await;
    let _ = socket.write_all(body.as_bytes()).await;
    let _ = socket.shutdown().await;
}

fn error(msg: &str) -> serde_json::Value {
    serde_json::json!({ "error": msg })
}

async fn handle(
    mut socket: TcpStream,
    port: u16,
    manager: Weak<ManagerState>,
    shared: Arc<Shared>,
) {
    let req = match tokio::time::timeout(Duration::from_secs(5), read_request(&mut socket)).await {
        Ok(Ok(r)) => r,
        Ok(Err((status, msg))) => return respond(&mut socket, status, error(msg), None).await,
        Err(_) => return respond(&mut socket, 408, error("timeout"), None).await,
    };
    let host = req
        .headers
        .get("host")
        .map(String::as_str)
        .unwrap_or_default();
    if host != format!("127.0.0.1:{port}") && host != format!("localhost:{port}") {
        return respond(&mut socket, 403, error("invalid host"), None).await;
    }
    let origin = req.headers.get("origin").cloned().unwrap_or_default();
    if !is_extension_origin(&origin) {
        return respond(&mut socket, 403, error("origin not allowed"), None).await;
    }
    let cors = Some(origin.as_str());
    if req.method == "OPTIONS" {
        return respond(&mut socket, 200, serde_json::json!({}), cors).await;
    }
    let presented = req
        .headers
        .get("authorization")
        .and_then(|v| v.strip_prefix("Bearer "))
        .unwrap_or_default();
    let authorized = {
        let token = shared.token.lock().unwrap_or_else(|e| e.into_inner());
        !token.is_empty() && constant_time_eq(token.as_bytes(), presented.as_bytes())
    };
    if !authorized {
        return respond(&mut socket, 401, error("invalid token"), cors).await;
    }
    let Some(state) = manager.upgrade() else {
        return respond(&mut socket, 503, error("shutting down"), cors).await;
    };
    let manager = DownloadManager::from_state(state);

    match (req.method.as_str(), req.path.as_str()) {
        ("GET" | "POST", "/v1/status") => {
            let body = serde_json::json!({ "app": "VORTEX", "version": env!("CARGO_PKG_VERSION"), "protocol": 1 });
            respond(&mut socket, 200, body, cors).await;
        }
        ("POST", "/v1/downloads") => {
            let limited = {
                let mut recent = shared.recent.lock().unwrap_or_else(|e| e.into_inner());
                let now = Instant::now();
                while recent
                    .front()
                    .is_some_and(|t| now.duration_since(*t) > RATE_WINDOW)
                {
                    recent.pop_front();
                }
                if recent.len() >= RATE_LIMIT {
                    true
                } else {
                    recent.push_back(now);
                    false
                }
            };
            if limited {
                return respond(&mut socket, 429, error("too many requests"), cors).await;
            }
            let Ok(payload) = serde_json::from_slice::<ExtensionDownload>(&req.body) else {
                return respond(&mut socket, 400, error("invalid payload"), cors).await;
            };
            let Ok(url) = validate_download_url(&payload.url) else {
                return respond(&mut socket, 400, error("invalid url"), cors).await;
            };
            if let Some(r) = &payload.referer
                && validate_download_url(r).is_err()
            {
                return respond(&mut socket, 400, error("invalid referer"), cors).await;
            }
            let settings = manager.current_settings().await;
            if settings.browser_auto_accept {
                match manager.add_download(to_add(payload)).await {
                    Ok(view) => {
                        respond(
                            &mut socket,
                            201,
                            serde_json::json!({ "status": "added", "id": view.id }),
                            cors,
                        )
                        .await
                    }
                    Err(err) => respond(&mut socket, 422, error(&err.to_string()), cors).await,
                }
                return;
            }
            let id = uuid::Uuid::new_v4().to_string();
            let queued = {
                let mut queue = shared.pending.lock().unwrap_or_else(|e| e.into_inner());
                if queue.len() >= MAX_PENDING {
                    false
                } else {
                    queue.push_back(Pending {
                        view: PendingRequest {
                            id: id.clone(),
                            url: url.to_string(),
                            filename: payload.filename.clone(),
                            referer: payload.referer.clone(),
                            has_cookies: payload.cookies.as_deref().is_some_and(|c| !c.is_empty()),
                            origin: origin.clone(),
                            received_at: now_ms(),
                        },
                        payload,
                    });
                    true
                }
            };
            if !queued {
                return respond(&mut socket, 429, error("too many pending requests"), cors).await;
            }
            manager.events().browser_request();
            respond(
                &mut socket,
                202,
                serde_json::json!({ "status": "pending", "id": id }),
                cors,
            )
            .await;
        }
        _ => respond(&mut socket, 404, error("not found"), cors).await,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn checks_origins_and_tokens() {
        assert!(is_extension_origin("chrome-extension://abcdefghijklmnop"));
        assert!(is_extension_origin("moz-extension://1234-abcd"));
        assert!(!is_extension_origin("https://evil.example"));
        assert!(!is_extension_origin("chrome-extension://"));
        assert!(!is_extension_origin("null"));
        assert!(constant_time_eq(b"abc", b"abc"));
        assert!(!constant_time_eq(b"abc", b"abd"));
        assert_eq!(new_token().len(), 64);
    }
}
