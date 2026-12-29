//! Compares VORTEX with single-connection downloaders under simulated
//! network conditions.
//!
//! Run with `cargo run --release --example benchmark`.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use vortex_lib::config::AppPaths;
use vortex_lib::database::models::DownloadStatus;
use vortex_lib::engine::manager::{AddDownload, DownloadManager, DownloadProgress, Telemetry};
use vortex_lib::events::{ChangeScope, EventSink};
use vortex_lib::filesystem::checksum::{Sha256Hasher, sha256_file};

const MIB: usize = 1024 * 1024;

#[derive(Clone, Copy)]
struct Scenario {
    name: &'static str,
    size: usize,
    /// Bytes per second allowed on each connection; 0 is unlimited.
    per_connection: u64,
    /// Bytes per second shared by all connections; 0 is unlimited.
    total: u64,
    latency: Duration,
}

/// Rate limiter that tolerates timer oversleep by allowing a small catch-up.
struct Pacer {
    rate: u64,
    next: Mutex<Instant>,
}

impl Pacer {
    fn new(rate: u64) -> Self {
        Self {
            rate,
            next: Mutex::new(Instant::now()),
        }
    }

    /// Reserves time for `bytes` and returns when the transfer may proceed.
    fn reserve(&self, bytes: usize, not_before: Instant) -> Instant {
        if self.rate == 0 {
            return not_before;
        }
        let mut next = self.next.lock().unwrap();
        let floor = Instant::now() - Duration::from_millis(20);
        let start = (*next).max(floor).max(not_before);
        *next = start + Duration::from_secs_f64(bytes as f64 / self.rate as f64);
        start
    }
}

async fn serve(scenario: Scenario, body: Arc<Vec<u8>>) -> (String, tokio::task::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let shared = Arc::new(Pacer::new(scenario.total));
    let task = tokio::spawn(async move {
        while let Ok((socket, _)) = listener.accept().await {
            let (body, shared) = (body.clone(), shared.clone());
            tokio::spawn(async move {
                let _ = connection(socket, scenario, body, shared).await;
            });
        }
    });
    (format!("http://{addr}/bench.bin"), task)
}

async fn connection(
    mut socket: TcpStream,
    sc: Scenario,
    body: Arc<Vec<u8>>,
    shared: Arc<Pacer>,
) -> std::io::Result<()> {
    let own = Pacer::new(sc.per_connection);
    let mut buf = Vec::new();
    let mut tmp = [0u8; 4096];
    loop {
        let end = loop {
            if let Some(i) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                break i;
            }
            let n = socket.read(&mut tmp).await?;
            if n == 0 {
                return Ok(());
            }
            buf.extend_from_slice(&tmp[..n]);
        };
        let head = String::from_utf8_lossy(&buf[..end]).into_owned();
        buf.drain(..end + 4);
        tokio::time::sleep(sc.latency).await;
        let method = head.split(' ').next().unwrap_or_default().to_string();
        let range = head.lines().find_map(|l| {
            let (k, v) = l.split_once(':')?;
            k.eq_ignore_ascii_case("range")
                .then(|| v.trim().to_string())
        });
        let total = body.len();
        let (start, stop, partial) = match range.as_deref().and_then(|r| r.strip_prefix("bytes=")) {
            Some(spec) => {
                let (a, b) = spec.split_once('-').unwrap();
                let a: usize = a.parse().unwrap();
                let b: usize = b.parse().unwrap_or(total - 1).min(total - 1);
                (a, b, true)
            }
            None => (0, total - 1, false),
        };
        let mut resp = String::from(if partial {
            "HTTP/1.1 206 Partial Content\r\n"
        } else {
            "HTTP/1.1 200 OK\r\n"
        });
        resp.push_str(&format!(
            "Content-Length: {}\r\nAccept-Ranges: bytes\r\nETag: \"bench\"\r\nContent-Type: application/octet-stream\r\n",
            stop - start + 1
        ));
        if partial {
            resp.push_str(&format!("Content-Range: bytes {start}-{stop}/{total}\r\n"));
        }
        resp.push_str("\r\n");
        socket.write_all(resp.as_bytes()).await?;
        if method == "HEAD" {
            continue;
        }
        for chunk in body[start..=stop].chunks(32 * 1024) {
            let at = own.reserve(chunk.len(), Instant::now() - Duration::from_millis(20));
            let at = shared.reserve(chunk.len(), at);
            if at > Instant::now() {
                tokio::time::sleep_until(at.into()).await;
            }
            socket.write_all(chunk).await?;
        }
    }
}

struct Quiet;
impl EventSink for Quiet {
    fn telemetry(&self, _: &Telemetry) {}
    fn state_changed(&self, _: ChangeScope) {}
    fn progress(&self, _: &[DownloadProgress]) {}
}

async fn vortex(url: &str, dir: &Path, connections: u32) -> (Duration, PathBuf) {
    let paths = AppPaths::new(dir.join("data"), dir.join("out")).unwrap();
    let manager = DownloadManager::start(paths, Arc::new(Quiet))
        .await
        .unwrap();
    let started = Instant::now();
    let view = manager
        .add_download(AddDownload {
            url: url.into(),
            connections: Some(connections),
            ..Default::default()
        })
        .await
        .unwrap();
    loop {
        let d = manager.repository().get_download(&view.id).await.unwrap();
        match d.status {
            DownloadStatus::Completed => break,
            DownloadStatus::Failed => panic!("download failed: {:?}", d.error_message),
            _ => tokio::time::sleep(Duration::from_millis(5)).await,
        }
    }
    let elapsed = started.elapsed();
    manager.shutdown().await;
    (elapsed, dir.join("out").join("bench.bin"))
}

async fn plain(url: &str, dir: &Path) -> (Duration, PathBuf) {
    let path = dir.join("plain.bin");
    let started = Instant::now();
    let mut response = reqwest::get(url).await.unwrap();
    let mut file = tokio::fs::File::create(&path).await.unwrap();
    while let Some(chunk) = response.chunk().await.unwrap() {
        file.write_all(&chunk).await.unwrap();
    }
    file.flush().await.unwrap();
    (started.elapsed(), path)
}

async fn curl(url: &str, dir: &Path) -> Option<(Duration, PathBuf)> {
    let path = dir.join("curl.bin");
    let (u, p) = (url.to_string(), path.clone());
    let started = Instant::now();
    let status = tokio::task::spawn_blocking(move || {
        std::process::Command::new("curl")
            .args(["-sSf", "-o"])
            .arg(&p)
            .arg(&u)
            .status()
    })
    .await
    .unwrap()
    .ok()?;
    status.success().then(|| (started.elapsed(), path))
}

fn median(mut v: Vec<f64>) -> f64 {
    v.sort_by(|a, b| a.partial_cmp(b).unwrap());
    v[v.len() / 2]
}

#[tokio::main]
async fn main() {
    let runs: usize = std::env::args()
        .nth(1)
        .and_then(|a| a.parse().ok())
        .unwrap_or(3);
    let only = std::env::args().nth(2);
    let scenarios = [
        Scenario {
            name: "per-connection cap 4 MiB/s, 40 ms latency",
            size: 32 * MIB,
            per_connection: 4 * MIB as u64,
            total: 0,
            latency: Duration::from_millis(40),
        },
        Scenario {
            name: "per-connection 8 MiB/s, link 32 MiB/s, 20 ms",
            size: 64 * MIB,
            per_connection: 8 * MIB as u64,
            total: 32 * MIB as u64,
            latency: Duration::from_millis(20),
        },
        Scenario {
            name: "shared link 16 MiB/s only, 20 ms",
            size: 32 * MIB,
            per_connection: 0,
            total: 16 * MIB as u64,
            latency: Duration::from_millis(20),
        },
        Scenario {
            name: "unthrottled loopback",
            size: 256 * MIB,
            per_connection: 0,
            total: 0,
            latency: Duration::ZERO,
        },
    ];
    println!("scenario,client,median_seconds,mib_per_second");
    for sc in scenarios {
        if only.as_deref().is_some_and(|o| !sc.name.contains(o)) {
            continue;
        }
        let body: Arc<Vec<u8>> = Arc::new(
            (0..sc.size)
                .map(|i| (i.wrapping_mul(2654435761) >> 13) as u8)
                .collect(),
        );
        let mut h = Sha256Hasher::default();
        h.update(&body);
        let expected = h.finish();
        let (url, server) = serve(sc, body).await;
        for client in ["curl", "reqwest", "vortex-1", "vortex-4", "vortex-8"] {
            let mut times = Vec::new();
            for _ in 0..runs {
                let dir = tempfile::tempdir().unwrap();
                let result = match client {
                    "curl" => curl(&url, dir.path()).await,
                    "reqwest" => Some(plain(&url, dir.path()).await),
                    c => Some(
                        vortex(
                            &url,
                            dir.path(),
                            c.trim_start_matches("vortex-").parse().unwrap(),
                        )
                        .await,
                    ),
                };
                let Some((elapsed, path)) = result else { break };
                assert_eq!(
                    sha256_file(&path).await.unwrap(),
                    expected,
                    "{client} produced a corrupt file"
                );
                times.push(elapsed.as_secs_f64());
            }
            if times.is_empty() {
                continue;
            }
            let t = median(times);
            println!(
                "\"{}\",{client},{t:.3},{:.1}",
                sc.name,
                (sc.size / MIB) as f64 / t
            );
        }
        server.abort();
    }
}
