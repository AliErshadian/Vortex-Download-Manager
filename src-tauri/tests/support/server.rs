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
    /// Required Authorization header value.
    pub require_auth: Option<String>,
    pub content_type: String,
    /// Answer this many upcoming GET requests with 503.
    pub fail_gets: usize,
    /// Answer this many upcoming GET requests with 429.
    pub fail_429: usize,
    /// Serve ranges without sending Accept-Ranges.
    pub hide_accept_ranges: bool,
    /// Ignore Range headers even though ranges are advertised.
    pub ignore_ranges: bool,
    /// Report a different ETag on range responses.
    pub range_etag: Option<String>,
    /// Maximum simultaneous GET responses before answering 503.
    pub max_parallel: Option<usize>,
    /// Extra delay per chunk for the first segment of the file.
    pub slow_start_delay: Duration,
    /// Stop sending after this many body bytes on the next GET but keep the
    /// connection open.
    pub stall_after: Option<usize>,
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
            require_auth: None,
            content_type: "application/octet-stream".into(),
            fail_gets: 0,
            fail_429: 0,
            hide_accept_ranges: false,
            ignore_ranges: false,
            range_etag: None,
            max_parallel: None,
            slow_start_delay: Duration::ZERO,
            stall_after: None,
        }
    }
}

#[derive(Debug, Clone)]
pub struct Request {
    pub method: String,
    pub path: String,
    pub range: Option<String>,
    pub headers: HashMap<String, String>,
}

#[derive(Default)]
struct State {
    resources: HashMap<String, Resource>,
    requests: Vec<Request>,
    active: usize,
    peak: usize,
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

    /// Highest number of GET responses served at the same time.
    pub fn peak_parallel(&self) -> usize {
        self.state.lock().unwrap().peak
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
            headers: headers.clone(),
        });
        let found = st.resources.get(&path).cloned();
        if method == "GET"
            && let Some(r) = st.resources.get_mut(&path)
        {
            r.drop_after = None;
            r.stall_after = None;
        }
        found
    };

    let Some(res) = resource else {
        socket
            .write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
            .await?;
        return Ok(());
    };
    if method == "GET" && res.fail_gets > 0 {
        if let Some(r) = state.lock().unwrap().resources.get_mut(&path) {
            r.fail_gets = r.fail_gets.saturating_sub(1);
        }
        socket
            .write_all(b"HTTP/1.1 503 Busy\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
            .await?;
        return Ok(());
    }
    if method == "GET" && res.fail_429 > 0 {
        if let Some(r) = state.lock().unwrap().resources.get_mut(&path) {
            r.fail_429 = r.fail_429.saturating_sub(1);
        }
        socket
            .write_all(
                b"HTTP/1.1 429 Too Many Requests\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
            )
            .await?;
        return Ok(());
    }
    if let Some(want) = &res.require_auth
        && headers.get("authorization") != Some(want)
    {
        socket
            .write_all(
                b"HTTP/1.1 401 Unauthorized\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
            )
            .await?;
        return Ok(());
    }
    if res.status != 200 {
        let head = format!(
            "HTTP/1.1 {} Error\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
            res.status
        );
        socket.write_all(head.as_bytes()).await?;
        return Ok(());
    }

    let mut _guard = None;
    if method == "GET" {
        let busy = {
            let mut st = state.lock().unwrap();
            if res.max_parallel.is_some_and(|m| st.active >= m) {
                true
            } else {
                st.active += 1;
                st.peak = st.peak.max(st.active);
                false
            }
        };
        if busy {
            socket
                .write_all(b"HTTP/1.1 503 Busy\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
                .await?;
            return Ok(());
        }
        _guard = Some(ActiveGuard(state.clone()));
    }

    let total = res.body.len();
    let mut start = 0;
    let mut end = total.saturating_sub(1);
    let mut partial = false;
    if res.ranges
        && !res.ignore_ranges
        && let Some(spec) = range.as_deref().and_then(|r| r.strip_prefix("bytes="))
    {
        let if_range_ok = headers
            .get("if-range")
            .is_none_or(|v| Some(v) == res.etag.as_ref());
        if if_range_ok {
            let (a, b) = spec.split_once('-').unwrap_or(("0", ""));
            start = a.parse().unwrap_or(0);
            if let Ok(b) = b.parse::<usize>() {
                end = b.min(total.saturating_sub(1));
            }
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
        start = if start > 0 { start - 1 } else { 1 };
    }
    let len = if total == 0 { 0 } else { end + 1 - start };

    let mut head = String::from(if partial {
        "HTTP/1.1 206 Partial Content\r\n"
    } else {
        "HTTP/1.1 200 OK\r\n"
    });
    head.push_str(&format!(
        "Content-Type: {}\r\nConnection: close\r\n",
        res.content_type
    ));
    if !res.no_length {
        head.push_str(&format!("Content-Length: {len}\r\n"));
    }
    if !res.hide_accept_ranges {
        let value = if res.ranges { "bytes" } else { "none" };
        head.push_str(&format!("Accept-Ranges: {value}\r\n"));
    }
    let etag = if partial {
        res.range_etag.as_ref().or(res.etag.as_ref())
    } else {
        res.etag.as_ref()
    };
    if let Some(etag) = etag {
        head.push_str(&format!("ETag: {etag}\r\n"));
    }
    if partial {
        head.push_str(&format!("Content-Range: bytes {start}-{end}/{total}\r\n"));
    }
    head.push_str("\r\n");
    socket.write_all(head.as_bytes()).await?;
    if method == "HEAD" {
        return Ok(());
    }

    let mut body = &res.body[start..start + len];
    let delay = if start == 0 && !res.slow_start_delay.is_zero() {
        res.slow_start_delay
    } else {
        res.chunk_delay
    };
    if let Some(limit) = res.drop_after {
        body = &body[..limit.min(body.len())];
    }
    if let Some(limit) = res.stall_after {
        socket.write_all(&body[..limit.min(body.len())]).await?;
        socket.flush().await?;
        tokio::time::sleep(Duration::from_secs(120)).await;
        return Ok(());
    }
    for chunk in body.chunks(16 * 1024) {
        socket.write_all(chunk).await?;
        if !delay.is_zero() {
            socket.flush().await?;
            tokio::time::sleep(delay).await;
        }
    }
    socket.shutdown().await
}

struct ActiveGuard(Arc<Mutex<State>>);

impl Drop for ActiveGuard {
    fn drop(&mut self) {
        self.0.lock().unwrap().active -= 1;
    }
}
