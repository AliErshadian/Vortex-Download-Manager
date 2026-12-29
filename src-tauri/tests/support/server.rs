//! Local HTTP/1.1 test server that simulates different server behaviours.

#![allow(dead_code)]

use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

#[derive(Debug, Clone)]
pub struct Resource {
    pub body: Arc<Vec<u8>>,
    pub etag: Option<String>,
    pub ranges: bool,
    /// Delay between 16 KiB chunks.
    pub chunk_delay: Duration,
    /// Close the connection after this many body bytes on the next GET.
    pub drop_after: Option<usize>,
    /// Omit Content-Length and end the body by closing the connection.
    pub no_length: bool,
    /// Answer range requests with a range that starts at the wrong offset.
    pub bad_range: bool,
    pub status: u16,
}

impl Resource {
    pub fn new(len: usize) -> Self {
        Self {
            body: Arc::new((0..len).map(|i| (i.wrapping_mul(31) % 251) as u8).collect()),
            etag: Some("\"v1\"".into()),
            ranges: true,
            chunk_delay: Duration::ZERO,
            drop_after: None,
            no_length: false,
            bad_range: false,
            status: 200,
        }
    }
}

#[derive(Debug, Clone)]
pub struct Request {
    pub method: String,
    pub path: String,
    pub range: Option<String>,
}

#[derive(Default)]
struct State {
    resources: HashMap<String, Resource>,
    requests: Vec<Request>,
}

pub struct TestServer {
    addr: SocketAddr,
    state: Arc<Mutex<State>>,
    task: tokio::task::JoinHandle<()>,
}

impl TestServer {
    pub async fn start() -> Self {
        Self::bind("127.0.0.1:0").await
    }

    pub async fn bind(addr: &str) -> Self {
        let listener = TcpListener::bind(addr).await.expect("bind test server");
        let addr = listener.local_addr().unwrap();
        let state = Arc::new(Mutex::new(State::default()));
        let shared = state.clone();
        let task = tokio::spawn(async move {
            while let Ok((socket, _)) = listener.accept().await {
                let state = shared.clone();
                tokio::spawn(async move {
                    let _ = handle(socket, state).await;
                });
            }
        });
        Self { addr, state, task }
    }

    pub fn add(&self, path: &str, resource: Resource) -> String {
        self.state
            .lock()
            .unwrap()
            .resources
            .insert(path.into(), resource);
        self.url(path)
    }

    pub fn update(&self, path: &str, f: impl FnOnce(&mut Resource)) {
        f(self
            .state
            .lock()
            .unwrap()
            .resources
            .get_mut(path)
            .expect("resource"));
    }

    pub fn url(&self, path: &str) -> String {
        format!("http://{}{path}", self.addr)
    }

    pub fn requests(&self) -> Vec<Request> {
        self.state.lock().unwrap().requests.clone()
    }

    pub fn gets(&self) -> Vec<Request> {
        self.requests()
            .into_iter()
            .filter(|r| r.method == "GET")
            .collect()
    }
}

impl Drop for TestServer {
    fn drop(&mut self) {
        self.task.abort();
    }
}

async fn handle(mut socket: TcpStream, state: Arc<Mutex<State>>) -> std::io::Result<()> {
    let mut buf = Vec::new();
    let mut tmp = [0u8; 1024];
    while !buf.windows(4).any(|w| w == b"\r\n\r\n") {
        let n = socket.read(&mut tmp).await?;
        if n == 0 {
            return Ok(());
        }
        buf.extend_from_slice(&tmp[..n]);
    }
    let text = String::from_utf8_lossy(&buf).into_owned();
    let mut lines = text.lines();
    let mut first = lines.next().unwrap_or_default().split_whitespace();
    let method = first.next().unwrap_or_default().to_string();
    let path = first.next().unwrap_or_default().to_string();
    let headers: HashMap<String, String> = lines
        .filter_map(|l| l.split_once(':'))
        .map(|(k, v)| (k.trim().to_ascii_lowercase(), v.trim().to_string()))
        .collect();
    let range = headers.get("range").cloned();

    let resource = {
        let mut st = state.lock().unwrap();
        st.requests.push(Request {
            method: method.clone(),
            path: path.clone(),
            range: range.clone(),
        });
        let found = st.resources.get(&path).cloned();
        if method == "GET"
            && let Some(r) = st.resources.get_mut(&path)
        {
            r.drop_after = None;
        }
        found
    };

    let Some(res) = resource else {
        socket
            .write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
            .await?;
        return Ok(());
    };
    if res.status != 200 {
        let head = format!(
            "HTTP/1.1 {} Error\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
            res.status
        );
        socket.write_all(head.as_bytes()).await?;
        return Ok(());
    }

    let total = res.body.len();
    let mut start = 0;
    let mut partial = false;
    if res.ranges
        && let Some(spec) = range.as_deref().and_then(|r| r.strip_prefix("bytes="))
    {
        let if_range_ok = headers
            .get("if-range")
            .is_none_or(|v| Some(v) == res.etag.as_ref());
        if if_range_ok {
            start = spec.split('-').next().unwrap_or("0").parse().unwrap_or(0);
            if start >= total {
                let head = format!(
                    "HTTP/1.1 416 Range Not Satisfiable\r\nContent-Range: bytes */{total}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                );
                socket.write_all(head.as_bytes()).await?;
                return Ok(());
            }
            partial = true;
        }
    }
    if partial && res.bad_range {
        start = start.saturating_sub(1);
    }

    let mut head = String::from(if partial {
        "HTTP/1.1 206 Partial Content\r\n"
    } else {
        "HTTP/1.1 200 OK\r\n"
    });
    head.push_str("Content-Type: application/octet-stream\r\nConnection: close\r\n");
    if !res.no_length {
        head.push_str(&format!("Content-Length: {}\r\n", total - start));
    }
    if res.ranges {
        head.push_str("Accept-Ranges: bytes\r\n");
    }
    if let Some(etag) = &res.etag {
        head.push_str(&format!("ETag: {etag}\r\n"));
    }
    if partial {
        head.push_str(&format!(
            "Content-Range: bytes {start}-{}/{total}\r\n",
            total - 1
        ));
    }
    head.push_str("\r\n");
    socket.write_all(head.as_bytes()).await?;
    if method == "HEAD" {
        return Ok(());
    }

    let mut body = &res.body[start..];
    if let Some(limit) = res.drop_after {
        body = &body[..limit.min(body.len())];
    }
    for chunk in body.chunks(16 * 1024) {
        socket.write_all(chunk).await?;
        if !res.chunk_delay.is_zero() {
            socket.flush().await?;
            tokio::time::sleep(res.chunk_delay).await;
        }
    }
    socket.shutdown().await
}
