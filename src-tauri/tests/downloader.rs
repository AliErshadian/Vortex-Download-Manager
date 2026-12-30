#[path = "support/server.rs"]
mod server;

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use server::{Resource, TestServer};
use vortex_lib::config::AppPaths;
use vortex_lib::config::AppSettings;
use vortex_lib::database::models::{
    Download, DownloadFilter, DownloadStatus, Recurrence, SegmentStatus,
};
use vortex_lib::engine::manager::{
    AddDownload, DownloadManager, DownloadProgress, ScheduleInput, Telemetry,
};
use vortex_lib::engine::scheduler::ScheduleState;
use vortex_lib::events::{ChangeScope, EventSink};
use vortex_lib::filesystem::checksum::Sha256Hasher;
use vortex_lib::filesystem::temp::temp_path;
use vortex_lib::utils::time::now_ms;

#[derive(Default)]
struct Recorder {
    changes: AtomicUsize,
    progress: Mutex<Vec<DownloadProgress>>,
    notifications: Mutex<Vec<String>>,
    browser: AtomicUsize,
}

impl EventSink for Recorder {
    fn telemetry(&self, _: &Telemetry) {}
    fn notify(&self, title: &str, _: &str) {
        self.notifications.lock().unwrap().push(title.into());
    }
    fn browser_request(&self) {
        self.browser.fetch_add(1, Ordering::SeqCst);
    }
    fn state_changed(&self, _: ChangeScope) {
        self.changes.fetch_add(1, Ordering::SeqCst);
    }
    fn progress(&self, updates: &[DownloadProgress]) {
        self.progress.lock().unwrap().extend_from_slice(updates);
    }
}

struct Fixture {
    dir: tempfile::TempDir,
    manager: DownloadManager,
    events: Arc<Recorder>,
}

impl Fixture {
    async fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let events = Arc::new(Recorder::default());
        let manager = start(dir.path(), events.clone()).await;
        Self {
            dir,
            manager,
            events,
        }
    }

    fn downloads(&self) -> PathBuf {
        self.dir.path().join("downloads").canonicalize().unwrap()
    }

    async fn add(&self, url: &str) -> String {
        self.manager
            .add_download(AddDownload {
                url: url.into(),
                connections: Some(1),
                ..Default::default()
            })
            .await
            .unwrap()
            .id
    }

    async fn get(&self, id: &str) -> Download {
        self.manager.repository().get_download(id).await.unwrap()
    }

    async fn wait_for(&self, id: &str, status: DownloadStatus) -> Download {
        for _ in 0..500 {
            let d = self.get(id).await;
            if d.status == status {
                return d;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        let d = self.get(id).await;
        panic!(
            "expected {status:?}, got {:?} ({:?})",
            d.status, d.error_message
        );
    }

    async fn wait_progress(&self, id: &str, at_least: i64) -> DownloadProgress {
        for _ in 0..500 {
            if let Some(p) = self
                .manager
                .publish_progress()
                .into_iter()
                .find(|p| p.id == id && p.downloaded_bytes >= at_least)
            {
                return p;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("download made no progress");
    }

    async fn configure(&self, f: impl FnOnce(&mut AppSettings)) {
        let mut settings = self.manager.settings().await.unwrap().settings;
        f(&mut settings);
        self.manager.update_settings(settings).await.unwrap();
    }

    fn temp(&self, id: &str) -> PathBuf {
        temp_path(&self.downloads(), id).unwrap()
    }
}

async fn start(dir: &Path, events: Arc<Recorder>) -> DownloadManager {
    let paths = AppPaths::new(dir.join("data"), dir.join("downloads")).unwrap();
    DownloadManager::start(paths, events).await.unwrap()
}

fn sha(bytes: &[u8]) -> String {
    let mut h = Sha256Hasher::default();
    h.update(bytes);
    h.finish()
}

fn slow(len: usize) -> Resource {
    Resource {
        chunk_delay: Duration::from_millis(15),
        ..Resource::new(len)
    }
}

#[tokio::test]
async fn downloads_and_verifies_a_file() {
    let server = TestServer::start().await;
    let res = Resource::new(1_000_000);
    let body = res.body.clone();
    let url = server.add("/file.bin", res);
    let f = Fixture::new().await;

    let id = f
        .manager
        .add_download(AddDownload {
            url,
            sha256: Some(sha(&body)),
            connections: Some(1),
            ..Default::default()
        })
        .await
        .unwrap()
        .id;
    let d = f.wait_for(&id, DownloadStatus::Completed).await;
    assert_eq!(
        std::fs::read(f.downloads().join("file.bin")).unwrap(),
        *body
    );
    assert_eq!(d.sha256_actual.as_deref(), Some(sha(&body).as_str()));
    assert_eq!(d.downloaded_bytes, 1_000_000);
    assert!(d.temp_path.is_none() && d.completed_at.is_some());
    assert!(!f.temp(&id).exists());
    let segments = f.manager.repository().segments(&id).await.unwrap();
    assert_eq!(segments.len(), 1);
    assert_eq!(segments[0].status, SegmentStatus::Completed);
    assert_eq!(server.gets().len(), 1);
}

#[tokio::test]
async fn handles_empty_and_unknown_length_bodies() {
    let server = TestServer::start().await;
    let empty = server.add("/empty.bin", Resource::new(0));
    let res = Resource {
        no_length: true,
        ranges: false,
        ..Resource::new(200_000)
    };
    let body = res.body.clone();
    let stream = server.add("/stream.bin", res);
    let f = Fixture::new().await;

    let a = f.add(&empty).await;
    let b = f.add(&stream).await;
    assert_eq!(
        f.wait_for(&a, DownloadStatus::Completed).await.total_bytes,
        Some(0)
    );
    let d = f.wait_for(&b, DownloadStatus::Completed).await;
    assert_eq!(d.total_bytes, Some(200_000));
    assert_eq!(
        std::fs::read(f.downloads().join("stream.bin")).unwrap(),
        *body
    );
}

#[tokio::test]
async fn pause_and_resume_continue_from_offset() {
    let server = TestServer::start().await;
    let res = slow(2 * 1024 * 1024);
    let body = res.body.clone();
    let url = server.add("/big.bin", res);
    let f = Fixture::new().await;

    let id = f.add(&url).await;
    let live = f.wait_progress(&id, 128 * 1024).await;
    assert_eq!(live.active_connections, 1);
    assert!(live.speed > 0);
    assert!(live.eta_seconds.is_some());
    assert!(!f.events.progress.lock().unwrap().is_empty());

    let paused = f.manager.pause_download(&id).await.unwrap();
    assert_eq!(paused.status, DownloadStatus::Paused);
    let offset = paused.downloaded_bytes;
    assert!(offset >= 128 * 1024 && offset < body.len() as i64);
    assert_eq!(std::fs::metadata(f.temp(&id)).unwrap().len(), offset as u64);
    assert!(f.manager.publish_progress().is_empty());

    server.update("/big.bin", |r| r.chunk_delay = Duration::ZERO);
    f.manager.resume_download(&id).await.unwrap();
    f.wait_for(&id, DownloadStatus::Completed).await;
    let gets = server.gets();
    assert_eq!(gets.len(), 2);
    assert_eq!(
        gets[1].range.as_deref(),
        Some(format!("bytes={offset}-").as_str())
    );
    assert_eq!(std::fs::read(f.downloads().join("big.bin")).unwrap(), *body);
}

#[tokio::test]
async fn checkpoints_progress_while_running() {
    let server = TestServer::start().await;
    let url = server.add("/slow.bin", slow(4 * 1024 * 1024));
    let f = Fixture::new().await;
    let id = f.add(&url).await;
    f.wait_for(&id, DownloadStatus::Downloading).await;
    tokio::time::sleep(Duration::from_millis(1500)).await;
    let d = f.get(&id).await;
    assert_eq!(d.status, DownloadStatus::Downloading);
    assert!(d.downloaded_bytes > 0);
    let seg = &f.manager.repository().segments(&id).await.unwrap()[0];
    assert_eq!(seg.downloaded_bytes, d.downloaded_bytes);
    f.manager.cancel_download(&id).await.unwrap();
}

#[tokio::test]
async fn cancel_stops_transfer_and_removes_temp_file() {
    let server = TestServer::start().await;
    let url = server.add("/c.bin", slow(2 * 1024 * 1024));
    let f = Fixture::new().await;
    let id = f.add(&url).await;
    f.wait_progress(&id, 32 * 1024).await;
    assert!(f.temp(&id).exists());

    let view = f.manager.cancel_download(&id).await.unwrap();
    assert_eq!(view.status, DownloadStatus::Cancelled);
    assert!(!f.temp(&id).exists());
    assert!(!f.downloads().join("c.bin").exists());
    assert!(f.manager.publish_progress().is_empty());
    assert!(f.manager.resume_download(&id).await.is_err());
}

#[tokio::test]
async fn restarts_when_server_lacks_ranges() {
    let server = TestServer::start().await;
    let res = Resource {
        ranges: false,
        ..slow(1024 * 1024)
    };
    let body = res.body.clone();
    let url = server.add("/n.bin", res);
    let f = Fixture::new().await;
    let id = f.add(&url).await;
    f.wait_progress(&id, 64 * 1024).await;
    f.manager.pause_download(&id).await.unwrap();
    server.update("/n.bin", |r| r.chunk_delay = Duration::ZERO);
    f.manager.resume_download(&id).await.unwrap();
    f.wait_for(&id, DownloadStatus::Completed).await;
    assert!(server.gets()[1].range.is_none());
    assert_eq!(std::fs::read(f.downloads().join("n.bin")).unwrap(), *body);
}

#[tokio::test]
async fn restarts_when_resource_changed() {
    let server = TestServer::start().await;
    let url = server.add("/e.bin", slow(1024 * 1024));
    let f = Fixture::new().await;
    let id = f.add(&url).await;
    f.wait_progress(&id, 64 * 1024).await;
    f.manager.pause_download(&id).await.unwrap();
    let replacement = Arc::new(vec![7u8; 1024 * 1024]);
    server.update("/e.bin", |r| {
        r.body = replacement.clone();
        r.etag = Some("\"v2\"".into());
        r.chunk_delay = Duration::ZERO;
    });
    f.manager.resume_download(&id).await.unwrap();
    let d = f.wait_for(&id, DownloadStatus::Completed).await;
    assert_eq!(d.etag.as_deref(), Some("\"v2\""));
    assert_eq!(
        std::fs::read(f.downloads().join("e.bin")).unwrap(),
        *replacement
    );
}

#[tokio::test]
async fn rejects_invalid_resume_range() {
    let server = TestServer::start().await;
    let res = slow(1024 * 1024);
    let body = res.body.clone();
    let url = server.add("/r.bin", res);
    let f = Fixture::new().await;
    let id = f.add(&url).await;
    f.wait_progress(&id, 64 * 1024).await;
    f.manager.pause_download(&id).await.unwrap();
    server.update("/r.bin", |r| {
        r.bad_range = true;
        r.chunk_delay = Duration::ZERO;
    });
    f.manager.resume_download(&id).await.unwrap();
    let d = f.wait_for(&id, DownloadStatus::Failed).await;
    assert_eq!(d.downloaded_bytes, 0);
    f.manager.resume_download(&id).await.unwrap();
    f.wait_for(&id, DownloadStatus::Completed).await;
    assert_eq!(std::fs::read(f.downloads().join("r.bin")).unwrap(), *body);
}

#[tokio::test]
async fn interrupted_connection_fails_and_can_resume() {
    let server = TestServer::start().await;
    let res = Resource {
        drop_after: Some(300_000),
        ..Resource::new(1_000_000)
    };
    let body = res.body.clone();
    let url = server.add("/i.bin", res);
    let f = Fixture::new().await;
    f.configure(|s| s.max_retries = 0).await;
    let id = f.add(&url).await;
    let d = f.wait_for(&id, DownloadStatus::Failed).await;
    assert!(d.error_message.is_some());
    assert!(d.downloaded_bytes > 0 && d.downloaded_bytes <= 300_000);
    assert!(f.temp(&id).exists());

    f.manager.resume_download(&id).await.unwrap();
    let done = f.wait_for(&id, DownloadStatus::Completed).await;
    assert!(done.error_message.is_none());
    assert_eq!(
        server.gets()[1].range.as_deref(),
        Some(format!("bytes={}-", d.downloaded_bytes).as_str())
    );
    assert_eq!(std::fs::read(f.downloads().join("i.bin")).unwrap(), *body);
}

#[tokio::test]
async fn resumes_automatically_after_restart() {
    let server = TestServer::start().await;
    let res = slow(2 * 1024 * 1024);
    let body = res.body.clone();
    let url = server.add("/s.bin", res);
    let mut f = Fixture::new().await;
    let id = f.add(&url).await;
    f.wait_progress(&id, 64 * 1024).await;
    f.manager.shutdown().await;

    server.update("/s.bin", |r| r.chunk_delay = Duration::ZERO);
    f.manager = start(f.dir.path(), f.events.clone()).await;
    f.wait_for(&id, DownloadStatus::Completed).await;
    assert!(server.gets()[1].range.is_some());
    assert_eq!(std::fs::read(f.downloads().join("s.bin")).unwrap(), *body);
}

#[tokio::test]
async fn user_paused_downloads_stay_paused_after_restart() {
    let server = TestServer::start().await;
    let url = server.add("/p.bin", slow(2 * 1024 * 1024));
    let mut f = Fixture::new().await;
    let id = f.add(&url).await;
    f.wait_progress(&id, 64 * 1024).await;
    f.manager.pause_download(&id).await.unwrap();
    f.manager.shutdown().await;
    f.manager = start(f.dir.path(), f.events.clone()).await;
    assert_eq!(f.get(&id).await.status, DownloadStatus::Paused);
    assert_eq!(server.gets().len(), 1);
}

#[tokio::test]
async fn checksum_mismatch_fails_without_final_file() {
    let server = TestServer::start().await;
    let url = server.add("/h.bin", Resource::new(10_000));
    let f = Fixture::new().await;
    let id = f
        .manager
        .add_download(AddDownload {
            url,
            sha256: Some("0".repeat(64)),
            connections: Some(1),
            ..Default::default()
        })
        .await
        .unwrap()
        .id;
    let d = f.wait_for(&id, DownloadStatus::Failed).await;
    assert!(d.error_message.unwrap().contains("checksum"));
    assert!(!f.downloads().join("h.bin").exists());
    f.manager.cancel_download(&id).await.unwrap();
    assert!(!f.temp(&id).exists());
}

#[tokio::test]
async fn rejects_bad_input_and_http_errors() {
    let server = TestServer::start().await;
    let f = Fixture::new().await;
    let add = |input: AddDownload| f.manager.add_download(input);
    assert!(
        add(AddDownload {
            url: "file:///etc/passwd".into(),
            connections: Some(1),
            ..Default::default()
        })
        .await
        .is_err()
    );
    assert!(
        add(AddDownload {
            url: server.url("/missing"),
            connections: Some(1),
            ..Default::default()
        })
        .await
        .is_err()
    );
    let url = server.add("/ok.bin", Resource::new(10));
    assert!(
        add(AddDownload {
            url: url.clone(),
            sha256: Some("nope".into()),
            connections: Some(1),
            ..Default::default()
        })
        .await
        .is_err()
    );
    assert!(
        add(AddDownload {
            url,
            save_dir: Some("relative/dir".into()),
            connections: Some(1),
            ..Default::default()
        })
        .await
        .is_err()
    );
    assert_eq!(f.manager.repository().counts().await.unwrap().total, 0);
}

#[tokio::test]
async fn custom_names_are_sanitized_and_unique() {
    let server = TestServer::start().await;
    let url = server.add("/u.bin", slow(512 * 1024));
    let f = Fixture::new().await;
    let input = AddDownload {
        url,
        filename: Some("../../evil.bin".into()),
        connections: Some(1),
        ..Default::default()
    };
    let a = f.manager.add_download(input.clone()).await.unwrap();
    let b = f
        .manager
        .add_download(AddDownload {
            allow_duplicate: true,
            ..input
        })
        .await
        .unwrap();
    assert_eq!(a.filename, "evil.bin");
    assert_eq!(b.filename, "evil (1).bin");
    f.wait_for(&a.id, DownloadStatus::Completed).await;
    f.wait_for(&b.id, DownloadStatus::Completed).await;
    assert!(f.downloads().join("evil.bin").exists());
    assert!(f.downloads().join("evil (1).bin").exists());
}

#[cfg(unix)]
#[tokio::test]
async fn write_failure_marks_download_failed() {
    use std::os::unix::fs::PermissionsExt;
    let server = TestServer::start().await;
    let url = server.add("/w.bin", Resource::new(1000));
    let f = Fixture::new().await;
    let locked = f.dir.path().join("locked");
    std::fs::create_dir(&locked).unwrap();
    std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o555)).unwrap();
    if std::fs::write(locked.join("probe"), b"").is_ok() {
        return; // Running as root; permissions are not enforced.
    }
    let id = f
        .manager
        .add_download(AddDownload {
            url,
            save_dir: Some(locked.to_string_lossy().into_owned()),
            connections: Some(1),
            ..Default::default()
        })
        .await
        .unwrap()
        .id;
    let d = f.wait_for(&id, DownloadStatus::Failed).await;
    assert!(d.error_message.unwrap().contains("file system"));
    std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o755)).unwrap();
}

// ---- Segmented downloads ------------------------------------------------

const MIB: usize = 1024 * 1024;

async fn add_with(f: &Fixture, url: &str, connections: u32) -> String {
    f.manager
        .add_download(AddDownload {
            url: url.into(),
            connections: Some(connections),
            ..Default::default()
        })
        .await
        .unwrap()
        .id
}

fn range_of(r: &server::Request) -> (usize, usize) {
    let spec = r
        .range
        .as_deref()
        .expect("range request")
        .strip_prefix("bytes=")
        .unwrap();
    let (a, b) = spec.split_once('-').unwrap();
    (a.parse().unwrap(), b.parse().unwrap())
}

#[tokio::test]
async fn segmented_download_uses_parallel_connections() {
    let server = TestServer::start().await;
    let res = Resource {
        chunk_delay: Duration::from_millis(2),
        ..Resource::new(8 * MIB + 123)
    };
    let body = res.body.clone();
    let url = server.add("/seg.bin", res);
    let f = Fixture::new().await;
    let id = add_with(&f, &url, 4).await;
    let live = f.wait_progress(&id, 256 * 1024).await;
    assert!(live.segments.len() >= 2);
    let d = f.wait_for(&id, DownloadStatus::Completed).await;
    assert_eq!(d.sha256_actual.as_deref(), Some(sha(&body).as_str()));
    assert_eq!(std::fs::read(f.downloads().join("seg.bin")).unwrap(), *body);
    let mut ranges: Vec<_> = server.gets().iter().map(range_of).collect();
    ranges.sort();
    assert_eq!(ranges.len(), 4);
    assert_eq!(ranges[0].0, 0);
    for pair in ranges.windows(2) {
        assert_eq!(pair[0].1 + 1, pair[1].0);
    }
    assert_eq!(ranges[3].1, body.len() - 1);
    assert!(server.peak_parallel() >= 2);
    let segs = f.manager.repository().segments(&id).await.unwrap();
    assert!(segs.iter().all(|s| s.status == SegmentStatus::Completed));
}

#[tokio::test]
async fn idle_connections_take_over_slow_segments() {
    let server = TestServer::start().await;
    let res = Resource {
        slow_start_delay: Duration::from_millis(20),
        ..Resource::new(8 * MIB)
    };
    let body = res.body.clone();
    let url = server.add("/dyn.bin", res);
    let f = Fixture::new().await;
    let id = add_with(&f, &url, 2).await;
    f.wait_for(&id, DownloadStatus::Completed).await;
    assert!(server.gets().len() > 2, "expected a segment to be split");
    assert_eq!(std::fs::read(f.downloads().join("dyn.bin")).unwrap(), *body);
}

#[tokio::test]
async fn segmented_pause_and_resume() {
    let server = TestServer::start().await;
    let res = slow(8 * MIB);
    let body = res.body.clone();
    let url = server.add("/sp.bin", res);
    let f = Fixture::new().await;
    let id = add_with(&f, &url, 4).await;
    f.wait_progress(&id, 512 * 1024).await;
    let paused = f.manager.pause_download(&id).await.unwrap();
    assert_eq!(paused.status, DownloadStatus::Paused);
    let segs = f.manager.repository().segments(&id).await.unwrap();
    assert_eq!(segs.len(), 4);
    assert_eq!(
        segs.iter().map(|s| s.downloaded_bytes).sum::<i64>(),
        paused.downloaded_bytes
    );
    let before = server.gets().len();

    server.update("/sp.bin", |r| r.chunk_delay = Duration::ZERO);
    f.manager.resume_download(&id).await.unwrap();
    f.wait_for(&id, DownloadStatus::Completed).await;
    let resumed: Vec<usize> = server.gets()[before..]
        .iter()
        .map(|r| range_of(r).0)
        .collect();
    for s in &segs {
        assert!(resumed.contains(&((s.start_byte + s.downloaded_bytes) as usize)));
    }
    assert_eq!(std::fs::read(f.downloads().join("sp.bin")).unwrap(), *body);
}

#[tokio::test]
async fn segmented_download_resumes_after_restart() {
    let server = TestServer::start().await;
    let res = slow(8 * MIB);
    let body = res.body.clone();
    let url = server.add("/sr.bin", res);
    let mut f = Fixture::new().await;
    let id = add_with(&f, &url, 4).await;
    f.wait_progress(&id, 512 * 1024).await;
    f.manager.shutdown().await;
    server.update("/sr.bin", |r| r.chunk_delay = Duration::ZERO);
    let before = server.gets().len();
    f.manager = start(f.dir.path(), f.events.clone()).await;
    f.wait_for(&id, DownloadStatus::Completed).await;
    assert!(server.gets()[before..].iter().all(|r| range_of(r).0 > 0));
    assert_eq!(std::fs::read(f.downloads().join("sr.bin")).unwrap(), *body);
}

#[tokio::test]
async fn resumes_after_a_crash() {
    let server = TestServer::start().await;
    let res = slow(8 * MIB);
    let body = res.body.clone();
    let url = server.add("/crash.bin", res);
    let mut f = Fixture::new().await;
    let id = add_with(&f, &url, 4).await;
    f.wait_progress(&id, 256 * 1024).await;
    f.manager.shutdown().await;
    // Simulate a crash: the row is still marked as downloading.
    let db = vortex_lib::database::connect(&f.dir.path().join("data/vortex.db"))
        .await
        .unwrap();
    sqlx::query("UPDATE downloads SET status = 'downloading' WHERE id = ?")
        .bind(&id)
        .execute(&db)
        .await
        .unwrap();
    db.close().await;
    server.update("/crash.bin", |r| r.chunk_delay = Duration::ZERO);
    f.manager = start(f.dir.path(), f.events.clone()).await;
    f.wait_for(&id, DownloadStatus::Completed).await;
    assert_eq!(
        std::fs::read(f.downloads().join("crash.bin")).unwrap(),
        *body
    );
}

#[tokio::test]
async fn does_not_segment_unsafe_resources() {
    let server = TestServer::start().await;
    let f = Fixture::new().await;
    let cases = [
        (
            "/norange.bin",
            Resource {
                ranges: false,
                ..Resource::new(4 * MIB)
            },
        ),
        (
            "/noetag.bin",
            Resource {
                etag: None,
                ..Resource::new(4 * MIB)
            },
        ),
        (
            "/weak.bin",
            Resource {
                etag: Some("W/\"x\"".into()),
                ..Resource::new(4 * MIB)
            },
        ),
        ("/small.bin", Resource::new(MIB)),
    ];
    for (path, res) in cases {
        let body = res.body.clone();
        let url = server.add(path, res);
        let id = add_with(&f, &url, 8).await;
        f.wait_for(&id, DownloadStatus::Completed).await;
        let gets: Vec<_> = server
            .gets()
            .into_iter()
            .filter(|r| r.path == path)
            .collect();
        assert_eq!(gets.len(), 1, "{path}");
        assert!(gets[0].range.is_none(), "{path}");
        assert_eq!(
            std::fs::read(f.downloads().join(&path[1..])).unwrap(),
            *body
        );
    }
}

#[tokio::test]
async fn falls_back_when_ranges_are_ignored() {
    let server = TestServer::start().await;
    let res = Resource {
        ignore_ranges: true,
        ..Resource::new(4 * MIB)
    };
    let body = res.body.clone();
    let url = server.add("/ign.bin", res);
    let f = Fixture::new().await;
    let id = add_with(&f, &url, 4).await;
    f.wait_for(&id, DownloadStatus::Completed).await;
    assert!(server.gets().last().unwrap().range.is_none());
    assert_eq!(std::fs::read(f.downloads().join("ign.bin")).unwrap(), *body);
}

#[tokio::test]
async fn detects_unadvertised_range_support() {
    let server = TestServer::start().await;
    let res = Resource {
        hide_accept_ranges: true,
        ..Resource::new(4 * MIB)
    };
    let body = res.body.clone();
    let url = server.add("/hid.bin", res);
    let f = Fixture::new().await;
    let plan = f.manager.inspect_url(&url).await.unwrap();
    assert!(plan.remote.accept_ranges);
    assert_eq!(plan.segments.len(), 4);
    let id = add_with(&f, &url, 4).await;
    f.wait_for(&id, DownloadStatus::Completed).await;
    assert_eq!(std::fs::read(f.downloads().join("hid.bin")).unwrap(), *body);
}

#[tokio::test]
async fn rejects_bad_segment_responses_on_resume() {
    for mode in ["range", "etag"] {
        let server = TestServer::start().await;
        let res = slow(8 * MIB);
        let body = res.body.clone();
        let url = server.add("/bad.bin", res);
        let f = Fixture::new().await;
        let id = add_with(&f, &url, 4).await;
        f.wait_progress(&id, 256 * 1024).await;
        f.manager.pause_download(&id).await.unwrap();
        server.update("/bad.bin", |r| {
            r.chunk_delay = Duration::ZERO;
            if mode == "range" {
                r.bad_range = true;
            } else {
                r.range_etag = Some("\"other\"".into());
            }
        });
        f.manager.resume_download(&id).await.unwrap();
        let d = f.wait_for(&id, DownloadStatus::Failed).await;
        assert_eq!(d.downloaded_bytes, 0, "{mode}");
        assert!(!f.downloads().join("bad.bin").exists());
        server.update("/bad.bin", |r| {
            r.bad_range = false;
            r.range_etag = None;
        });
        f.manager.resume_download(&id).await.unwrap();
        f.wait_for(&id, DownloadStatus::Completed).await;
        assert_eq!(std::fs::read(f.downloads().join("bad.bin")).unwrap(), *body);
    }
}

#[tokio::test]
async fn adapts_to_server_connection_limits() {
    let server = TestServer::start().await;
    let res = Resource {
        max_parallel: Some(2),
        chunk_delay: Duration::from_millis(1),
        ..Resource::new(8 * MIB)
    };
    let body = res.body.clone();
    let url = server.add("/lim.bin", res);
    let f = Fixture::new().await;
    let id = add_with(&f, &url, 8).await;
    f.wait_for(&id, DownloadStatus::Completed).await;
    assert!(server.peak_parallel() <= 2);
    assert_eq!(std::fs::read(f.downloads().join("lim.bin")).unwrap(), *body);
}

#[tokio::test]
async fn retries_when_the_last_connection_is_rate_limited() {
    let server = TestServer::start().await;
    let res = Resource {
        fail_429: 2,
        chunk_delay: Duration::from_millis(1),
        ..Resource::new(4 * MIB)
    };
    let body = res.body.clone();
    let url = server.add("/429.bin", res);
    let f = Fixture::new().await;
    let id = add_with(&f, &url, 4).await;
    f.wait_for(&id, DownloadStatus::Completed).await;
    assert_eq!(std::fs::read(f.downloads().join("429.bin")).unwrap(), *body);
}

#[tokio::test]
async fn cancels_segmented_download() {
    let server = TestServer::start().await;
    let url = server.add("/sc.bin", slow(8 * MIB));
    let f = Fixture::new().await;
    let id = add_with(&f, &url, 4).await;
    f.wait_progress(&id, 256 * 1024).await;
    f.manager.cancel_download(&id).await.unwrap();
    assert!(!f.temp(&id).exists());
    assert_eq!(f.manager.tick().active_connections, 0);
    assert!(
        f.manager
            .add_download(AddDownload {
                url,
                connections: Some(64),
                ..Default::default()
            })
            .await
            .is_err()
    );
}

#[tokio::test]
async fn uses_configured_connection_count() {
    let server = TestServer::start().await;
    let url = server.add("/cfg.bin", Resource::new(8 * MIB));
    let f = Fixture::new().await;
    let mut settings = f.manager.settings().await.unwrap().settings;
    settings.connections_per_download = 3;
    f.manager.update_settings(settings).await.unwrap();
    let view = f
        .manager
        .add_download(AddDownload {
            url,
            ..Default::default()
        })
        .await
        .unwrap();
    assert_eq!(view.max_connections, 3);
    f.wait_for(&view.id, DownloadStatus::Completed).await;
    assert!(server.gets().len() >= 3);
}

// ---- Queue, retries, scheduling and speed limit --------------------------

#[tokio::test]
async fn queue_respects_limit_and_priority() {
    let server = TestServer::start().await;
    let f = Fixture::new().await;
    f.configure(|s| s.max_concurrent_downloads = 1).await;
    let first = f.add(&server.add("/q1.bin", slow(4 * MIB))).await;
    f.wait_progress(&first, 16 * 1024).await;

    let add = |name: &'static str, priority: i64| {
        let url = server.add(name, Resource::new(64 * 1024));
        let m = f.manager.clone();
        async move {
            m.add_download(AddDownload {
                url,
                priority: Some(priority),
                connections: Some(1),
                ..Default::default()
            })
            .await
            .unwrap()
        }
    };
    let low = add("/low.bin", -1).await;
    let normal = add("/normal.bin", 0).await;
    let high = add("/high.bin", 1).await;
    let normal2 = add("/normal2.bin", 0).await;
    for v in [&low, &normal, &high, &normal2] {
        assert_eq!(v.status, DownloadStatus::Queued);
    }
    f.manager.move_in_queue(&normal2.id, true).await.unwrap();
    let order: Vec<String> = f
        .manager
        .list_downloads(DownloadFilter::Queued)
        .await
        .unwrap()
        .into_iter()
        .map(|d| d.id)
        .collect();
    assert_eq!(
        order,
        vec![
            high.id.clone(),
            normal2.id.clone(),
            normal.id.clone(),
            low.id.clone()
        ]
    );

    f.manager.cancel_download(&first).await.unwrap();
    for v in [&low, &normal, &high, &normal2] {
        f.wait_for(&v.id, DownloadStatus::Completed).await;
    }
    let paths: Vec<String> = server.gets().into_iter().map(|r| r.path).collect();
    assert_eq!(
        paths,
        [
            "/q1.bin",
            "/high.bin",
            "/normal2.bin",
            "/normal.bin",
            "/low.bin"
        ]
    );
}

#[tokio::test]
async fn raising_the_limit_starts_queued_downloads() {
    let server = TestServer::start().await;
    let f = Fixture::new().await;
    f.configure(|s| s.max_concurrent_downloads = 1).await;
    let a = f.add(&server.add("/a1.bin", slow(4 * MIB))).await;
    let b = f.add(&server.add("/b1.bin", slow(4 * MIB))).await;
    let c = f.add(&server.add("/c1.bin", slow(4 * MIB))).await;
    assert_eq!(f.get(&b).await.status, DownloadStatus::Queued);
    f.manager.set_priority(&c, 1).await.unwrap();
    assert!(f.manager.set_priority(&c, 5).await.is_err());
    f.configure(|s| s.max_concurrent_downloads = 2).await;
    f.wait_for(&c, DownloadStatus::Downloading).await;
    assert_eq!(f.get(&b).await.status, DownloadStatus::Queued);
    assert_eq!(
        f.manager.pause_download(&b).await.unwrap().status,
        DownloadStatus::Paused
    );
    f.manager.pause_download(&a).await.unwrap();
    assert_eq!(f.get(&b).await.status, DownloadStatus::Paused);
    f.manager.resume_download(&b).await.unwrap();
    f.wait_for(&b, DownloadStatus::Downloading).await;
    f.manager.shutdown().await;
}

#[tokio::test]
async fn retries_transient_failures_with_backoff() {
    let server = TestServer::start().await;
    let res = Resource {
        fail_gets: 2,
        ..Resource::new(100_000)
    };
    let body = res.body.clone();
    let url = server.add("/retry.bin", res);
    let f = Fixture::new().await;
    f.configure(|s| s.max_retries = 3).await;
    let started = std::time::Instant::now();
    let id = f.add(&url).await;
    let d = f.wait_for(&id, DownloadStatus::Completed).await;
    assert!(started.elapsed() >= Duration::from_millis(1200));
    assert_eq!(d.retry_count, 2);
    assert!(d.error_message.is_none());
    assert_eq!(server.gets().len(), 3);
    assert_eq!(
        std::fs::read(f.downloads().join("retry.bin")).unwrap(),
        *body
    );
}

#[tokio::test]
async fn gives_up_after_max_retries() {
    let server = TestServer::start().await;
    let url = server.add(
        "/never.bin",
        Resource {
            fail_gets: 100,
            ..Resource::new(1000)
        },
    );
    let f = Fixture::new().await;
    f.configure(|s| s.max_retries = 1).await;
    let id = f.add(&url).await;
    let d = f.wait_for(&id, DownloadStatus::Failed).await;
    assert_eq!(d.retry_count, 1);
    assert_eq!(server.gets().len(), 2);
}

#[tokio::test]
async fn retry_resumes_interrupted_transfer() {
    let server = TestServer::start().await;
    let res = Resource {
        drop_after: Some(200_000),
        ..Resource::new(800_000)
    };
    let body = res.body.clone();
    let url = server.add("/drop.bin", res);
    let f = Fixture::new().await;
    let id = f.add(&url).await;
    f.wait_for(&id, DownloadStatus::Completed).await;
    assert!(server.gets()[1].range.is_some());
    assert_eq!(
        std::fs::read(f.downloads().join("drop.bin")).unwrap(),
        *body
    );
}

#[tokio::test]
async fn pause_interrupts_retry_wait() {
    let server = TestServer::start().await;
    let url = server.add(
        "/wait.bin",
        Resource {
            fail_gets: 100,
            ..Resource::new(1000)
        },
    );
    let f = Fixture::new().await;
    let id = f.add(&url).await;
    for _ in 0..100 {
        if f.get(&id).await.retry_count > 0 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert_eq!(
        f.manager.pause_download(&id).await.unwrap().status,
        DownloadStatus::Paused
    );
}

#[tokio::test]
async fn scheduled_download_starts_and_stops() {
    let server = TestServer::start().await;
    let res = slow(8 * MIB);
    let body = res.body.clone();
    let url = server.add("/sched.bin", res);
    let f = Fixture::new().await;
    let now = now_ms();
    let view = f
        .manager
        .add_download(AddDownload {
            url,
            connections: Some(1),
            schedule: Some(ScheduleInput {
                start_at: now + 800,
                stop_at: Some(now + 2500),
                recurrence: Recurrence::Once,
            }),
            ..Default::default()
        })
        .await
        .unwrap();
    assert_eq!(view.status, DownloadStatus::Paused);
    assert_eq!(
        f.manager.schedules().await.unwrap()[0].state,
        ScheduleState::Upcoming
    );
    assert!(server.gets().is_empty());

    f.wait_for(&view.id, DownloadStatus::Downloading).await;
    assert_eq!(
        f.manager.schedules().await.unwrap()[0].state,
        ScheduleState::Running
    );
    let paused = f.wait_for(&view.id, DownloadStatus::Paused).await;
    assert!(paused.downloaded_bytes > 0);
    assert_eq!(
        f.manager.schedules().await.unwrap()[0].state,
        ScheduleState::Expired
    );

    server.update("/sched.bin", |r| r.chunk_delay = Duration::ZERO);
    f.manager
        .schedule_download(
            &view.id,
            ScheduleInput {
                start_at: now_ms() - 10,
                stop_at: None,
                recurrence: Recurrence::Daily,
            },
        )
        .await
        .unwrap();
    f.wait_for(&view.id, DownloadStatus::Completed).await;
    assert_eq!(
        std::fs::read(f.downloads().join("sched.bin")).unwrap(),
        *body
    );
}

#[tokio::test]
async fn disabled_and_deleted_schedules_do_not_run() {
    let server = TestServer::start().await;
    let url = server.add("/off.bin", Resource::new(1000));
    let f = Fixture::new().await;
    let view = f
        .manager
        .add_download(AddDownload {
            url,
            schedule: Some(ScheduleInput {
                start_at: now_ms() + 60_000,
                stop_at: None,
                recurrence: Recurrence::Once,
            }),
            ..Default::default()
        })
        .await
        .unwrap();
    let sid = f.manager.schedules().await.unwrap()[0].schedule.id.clone();
    let list = f.manager.set_schedule_enabled(&sid, false).await.unwrap();
    assert_eq!(list[0].state, ScheduleState::Disabled);
    assert!(f.manager.delete_schedule(&sid).await.unwrap().is_empty());
    assert_eq!(f.get(&view.id).await.status, DownloadStatus::Paused);
    assert!(
        f.manager
            .schedule_download(
                &view.id,
                ScheduleInput {
                    start_at: 2000,
                    stop_at: Some(1000),
                    recurrence: Recurrence::Once
                }
            )
            .await
            .is_err()
    );
}

#[tokio::test]
async fn speed_limit_throttles_all_connections() {
    let server = TestServer::start().await;
    let f = Fixture::new().await;
    f.configure(|s| s.speed_limit = 512 * 1024).await;
    let url = server.add("/lim2.bin", Resource::new(4 * MIB));
    let id = add_with(&f, &url, 4).await;
    f.wait_for(&id, DownloadStatus::Downloading).await;
    tokio::time::sleep(Duration::from_millis(2000)).await;
    let p = f
        .manager
        .publish_progress()
        .into_iter()
        .find(|p| p.id == id)
        .unwrap();
    // Two seconds at 512 KiB/s plus buffering slack.
    assert!(
        p.downloaded_bytes < 2 * MIB as i64,
        "{}",
        p.downloaded_bytes
    );
    assert!(p.downloaded_bytes > 256 * 1024, "{}", p.downloaded_bytes);
    f.configure(|s| s.speed_limit = 0).await;
    f.wait_for(&id, DownloadStatus::Completed).await;
}

#[tokio::test]
async fn traffic_counts_bytes_while_downloading() {
    let server = TestServer::start().await;
    let f = Fixture::new().await;
    let url = server.add("/t.bin", slow(4 * MIB));
    let id = f.add(&url).await;
    let p = f.wait_progress(&id, 128 * 1024).await;
    let snap = f.manager.dashboard().await.unwrap();
    let today = snap.traffic.last().unwrap().downloaded;
    assert!(today >= p.downloaded_bytes);
    assert_eq!(snap.traffic.last().unwrap().uploaded, 0);
    f.manager.cancel_download(&id).await.unwrap();
    let total: i64 = f
        .manager
        .dashboard()
        .await
        .unwrap()
        .traffic
        .iter()
        .map(|t| t.downloaded)
        .sum();
    assert!(total >= today);
    f.manager.shutdown().await;
    let m = start(f.dir.path(), f.events.clone()).await;
    let again: i64 = m
        .dashboard()
        .await
        .unwrap()
        .traffic
        .iter()
        .map(|t| t.downloaded)
        .sum();
    assert_eq!(again, total);
}

#[tokio::test]
async fn interrupted_download_keeps_its_place_after_restart() {
    let server = TestServer::start().await;
    let mut f = Fixture::new().await;
    f.configure(|s| s.max_concurrent_downloads = 1).await;
    let a = f.add(&server.add("/ra.bin", slow(4 * MIB))).await;
    let b = f.add(&server.add("/rb.bin", slow(4 * MIB))).await;
    f.wait_progress(&a, 32 * 1024).await;
    f.manager.shutdown().await;
    f.manager = start(f.dir.path(), f.events.clone()).await;
    f.wait_for(&a, DownloadStatus::Downloading).await;
    assert_eq!(f.get(&b).await.status, DownloadStatus::Queued);
    f.manager.shutdown().await;
}

// ---- Advanced features ---------------------------------------------------

use vortex_lib::config::settings::DuplicatePolicy;
use vortex_lib::network::auth::HttpAuth;

#[tokio::test]
async fn duplicate_detection_follows_policy() {
    let server = TestServer::start().await;
    let url = server.add("/dup.bin", Resource::new(100));
    let f = Fixture::new().await;
    let id = f.add(&url).await;
    f.wait_for(&id, DownloadStatus::Completed).await;
    assert_eq!(
        f.manager
            .inspect_url(&url)
            .await
            .unwrap()
            .duplicate_of
            .as_deref(),
        Some("dup.bin")
    );
    let again = || AddDownload {
        url: url.clone(),
        ..Default::default()
    };
    assert_eq!(
        f.manager.add_download(again()).await.unwrap_err().code(),
        "duplicate"
    );
    f.configure(|s| s.duplicate_policy = DuplicatePolicy::Skip)
        .await;
    assert!(
        f.manager
            .add_download(AddDownload {
                allow_duplicate: true,
                ..again()
            })
            .await
            .is_err()
    );
    f.configure(|s| s.duplicate_policy = DuplicatePolicy::Allow)
        .await;
    assert_eq!(
        f.manager.add_download(again()).await.unwrap().filename,
        "dup (1).bin"
    );
}

#[tokio::test]
async fn http_auth_is_used_and_stored_encrypted() {
    let server = TestServer::start().await;
    let res = Resource {
        require_auth: Some("Basic dXNlcjpwYXNz".into()),
        ..slow(4 * MIB)
    };
    let body = res.body.clone();
    let url = server.add("/auth.bin", res);
    let f = Fixture::new().await;
    assert!(f.manager.inspect_url(&url).await.is_err());
    let auth = HttpAuth::Basic {
        username: "user".into(),
        password: "pass".into(),
    };
    f.manager
        .inspect_authenticated(&url, Some(auth.clone()))
        .await
        .unwrap();
    let view = f
        .manager
        .add_download(AddDownload {
            url,
            auth: Some(auth),
            connections: Some(4),
            ..Default::default()
        })
        .await
        .unwrap();
    let sealed = f
        .manager
        .repository()
        .credentials(&view.id)
        .await
        .unwrap()
        .unwrap();
    assert!(!sealed.contains("dXNlcjpwYXNz"));
    assert!(
        !f.get(&view.id)
            .await
            .request_headers
            .contains("authorization")
    );
    f.wait_progress(&view.id, 64 * 1024).await;
    f.manager.pause_download(&view.id).await.unwrap();
    server.update("/auth.bin", |r| r.chunk_delay = Duration::ZERO);
    f.manager.resume_download(&view.id).await.unwrap();
    f.wait_for(&view.id, DownloadStatus::Completed).await;
    assert_eq!(
        std::fs::read(f.downloads().join("auth.bin")).unwrap(),
        *body
    );
    assert!(
        f.manager
            .repository()
            .credentials(&view.id)
            .await
            .unwrap()
            .is_none()
    );
}

#[tokio::test]
async fn custom_user_agent_and_temp_dir() {
    let server = TestServer::start().await;
    let url = server.add("/ua.bin", slow(4 * MIB));
    let f = Fixture::new().await;
    let tmp = f.dir.path().join("tmp");
    std::fs::create_dir(&tmp).unwrap();
    let tmp = tmp.canonicalize().unwrap();
    f.configure(|s| {
        s.user_agent = "CustomAgent/1.0".into();
        s.temp_dir = tmp.to_string_lossy().into_owned();
    })
    .await;
    let id = add_with(&f, &url, 4).await;
    f.wait_progress(&id, 64 * 1024).await;
    assert!(temp_path(&tmp, &id).unwrap().exists());
    assert!(!f.temp(&id).exists());
    server.update("/ua.bin", |r| r.chunk_delay = Duration::ZERO);
    f.manager.pause_download(&id).await.unwrap();
    f.manager.resume_download(&id).await.unwrap();
    f.wait_for(&id, DownloadStatus::Completed).await;
    assert!(f.downloads().join("ua.bin").exists());
    assert!(!temp_path(&tmp, &id).unwrap().exists());
    assert!(
        server
            .requests()
            .iter()
            .all(|r| r.headers["user-agent"] == "CustomAgent/1.0")
    );
}

#[tokio::test]
async fn detects_file_type_and_uses_category_folder() {
    let server = TestServer::start().await;
    let pdf = Resource {
        body: Arc::new(b"%PDF-1.4 test".to_vec()),
        ..Resource::new(1)
    };
    let url = server.add("/report", pdf);
    let f = Fixture::new().await;
    let id = f.add(&url).await;
    let d = f.wait_for(&id, DownloadStatus::Completed).await;
    assert_eq!(d.detected_type.as_deref(), Some("pdf"));
    assert_eq!(d.filename, "report.pdf");
    assert_eq!(d.category_id.as_deref(), Some("documents"));

    let docs = f.dir.path().join("docs");
    std::fs::create_dir(&docs).unwrap();
    f.manager
        .set_category_folder("documents", Some(docs.to_string_lossy().into_owned()))
        .await
        .unwrap();
    let url2 = server.add(
        "/other",
        Resource {
            content_type: "application/pdf".into(),
            ..Resource::new(10)
        },
    );
    let plan = f.manager.inspect_url(&url2).await.unwrap();
    assert_eq!(plan.filename, "other.pdf");
    assert_eq!(
        plan.save_dir,
        vortex_lib::config::settings::clean_dir(&docs.to_string_lossy()).unwrap()
    );
    f.configure(|s| s.category_folders = false).await;
    let plan = f.manager.inspect_url(&url2).await.unwrap();
    assert_eq!(
        plan.save_dir,
        vortex_lib::config::settings::clean_dir(&f.downloads().to_string_lossy()).unwrap()
    );
}

#[tokio::test]
async fn batch_import_and_export() {
    let server = TestServer::start().await;
    let a = server.add("/ba.bin", Resource::new(100));
    let b = server.add("/bb.bin", Resource::new(200));
    let f = Fixture::new().await;
    let urls = vortex_lib::engine::manager::parse_url_list(&format!(
        "{a}\n\n# comment\n{b}\n{a}\nfile:///etc/passwd\n"
    ));
    assert_eq!(urls.len(), 3);
    let r = f.manager.add_batch(urls, None).await.unwrap();
    assert_eq!((r.added, r.failed.len()), (2, 1));
    for d in f.manager.list_downloads(DownloadFilter::All).await.unwrap() {
        f.wait_for(&d.id, DownloadStatus::Completed).await;
    }
    let list = f.dir.path().join("list.json");
    assert_eq!(f.manager.export_list(list.clone()).await.unwrap(), 2);
    assert_eq!(
        f.manager.import_list(list.clone()).await.unwrap().skipped,
        2
    );
    assert_eq!(f.manager.clear_finished().await.unwrap(), 2);
    assert_eq!(f.manager.import_list(list).await.unwrap().added, 2);
}

#[tokio::test]
async fn bulk_actions_history_and_checksum() {
    let server = TestServer::start().await;
    let f = Fixture::new().await;
    f.configure(|s| s.max_retries = 0).await;
    let bad = server.add(
        "/bulk-bad.bin",
        Resource {
            fail_gets: 1,
            ..Resource::new(100)
        },
    );
    let id = f.add(&bad).await;
    f.wait_for(&id, DownloadStatus::Failed).await;
    assert_eq!(f.manager.retry_failed().await.unwrap(), 1);
    f.wait_for(&id, DownloadStatus::Completed).await;
    assert_eq!(
        f.manager.verify_checksum(&id, None).await.unwrap().matches,
        Some(true)
    );
    assert_eq!(
        f.manager
            .verify_checksum(&id, Some("0".repeat(64)))
            .await
            .unwrap()
            .matches,
        Some(false)
    );

    let s = f.add(&server.add("/bulk-slow.bin", slow(4 * MIB))).await;
    f.wait_progress(&s, 16 * 1024).await;
    assert!(f.manager.remove_download(&s).await.is_err());
    assert_eq!(f.manager.pause_all().await.unwrap(), 1);
    assert_eq!(f.manager.resume_all().await.unwrap(), 1);
    f.manager.pause_download(&s).await.unwrap();
    f.manager.remove_download(&s).await.unwrap();
    assert!(!f.temp(&s).exists());

    assert!(!f.manager.history().await.unwrap().is_empty());
    f.manager.clear_history().await.unwrap();
    assert!(f.manager.history().await.unwrap().is_empty());
}

#[tokio::test]
async fn notifications_and_auto_resume_settings() {
    let server = TestServer::start().await;
    let mut f = Fixture::new().await;
    let id = f.add(&server.add("/n1.bin", Resource::new(10))).await;
    f.wait_for(&id, DownloadStatus::Completed).await;
    for _ in 0..50 {
        if f.events.notifications.lock().unwrap().as_slice() == ["Download complete"] {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert_eq!(
        f.events.notifications.lock().unwrap().as_slice(),
        ["Download complete"]
    );
    f.configure(|s| {
        s.notifications = false;
        s.auto_resume = false;
    })
    .await;
    let id2 = f.add(&server.add("/n2.bin", Resource::new(10))).await;
    f.wait_for(&id2, DownloadStatus::Completed).await;
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert_eq!(f.events.notifications.lock().unwrap().len(), 1);

    let s = f.add(&server.add("/n3.bin", slow(4 * MIB))).await;
    f.wait_progress(&s, 16 * 1024).await;
    f.manager.shutdown().await;
    f.manager = start(f.dir.path(), f.events.clone()).await;
    assert_eq!(f.get(&s).await.status, DownloadStatus::Paused);
}

async fn bridge_call(
    port: u16,
    method: &str,
    path: &str,
    origin: &str,
    token: &str,
    host: &str,
    body: &str,
) -> (u16, String) {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let mut s = tokio::net::TcpStream::connect(("127.0.0.1", port))
        .await
        .unwrap();
    let req = format!(
        "{method} {path} HTTP/1.1\r\nHost: {host}\r\nOrigin: {origin}\r\nAuthorization: Bearer {token}\r\nContent-Length: {}\r\n\r\n{body}",
        body.len()
    );
    s.write_all(req.as_bytes()).await.unwrap();
    let mut out = String::new();
    s.read_to_string(&mut out).await.unwrap();
    let status = out.split(' ').nth(1).unwrap().parse().unwrap();
    (
        status,
        out.split("\r\n\r\n").nth(1).unwrap_or_default().to_string(),
    )
}

#[tokio::test]
async fn browser_bridge_is_authenticated_and_confirmed() {
    let server = TestServer::start().await;
    let url = server.add("/ext.bin", Resource::new(100));
    let f = Fixture::new().await;
    assert!(!f.manager.browser_status().await.running);
    let port = std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    f.configure(|s| {
        s.browser_integration = true;
        s.browser_port = port;
    })
    .await;
    assert!(f.manager.browser_status().await.running);
    let token = f.manager.browser_token().await.unwrap();
    let host = format!("127.0.0.1:{port}");
    let ext = "chrome-extension://abcdefgh";
    let body =
        format!(r#"{{"url":"{url}","referer":"https://example.com/page","cookies":"sid=1"}}"#);

    assert_eq!(
        bridge_call(port, "POST", "/v1/status", ext, &token, &host, "")
            .await
            .0,
        200
    );
    assert_eq!(
        bridge_call(port, "POST", "/v1/status", ext, "wrong", &host, "")
            .await
            .0,
        401
    );
    assert_eq!(
        bridge_call(
            port,
            "POST",
            "/v1/downloads",
            "https://evil.test",
            &token,
            &host,
            &body
        )
        .await
        .0,
        403
    );
    assert_eq!(
        bridge_call(
            port,
            "POST",
            "/v1/downloads",
            ext,
            &token,
            "evil.test",
            &body
        )
        .await
        .0,
        403
    );
    assert_eq!(
        bridge_call(
            port,
            "POST",
            "/v1/downloads",
            ext,
            &token,
            &host,
            r#"{"url":"file:///etc/passwd"}"#
        )
        .await
        .0,
        400
    );

    assert_eq!(
        bridge_call(port, "POST", "/v1/downloads", ext, &token, &host, &body)
            .await
            .0,
        202
    );
    assert_eq!(f.events.browser.load(Ordering::SeqCst), 1);
    let pending = f.manager.pending_browser_requests();
    assert!(pending[0].has_cookies);
    assert_eq!(f.manager.repository().counts().await.unwrap().total, 0);
    f.manager
        .resolve_browser_request(&pending[0].id, true)
        .await
        .unwrap();
    let d = f
        .manager
        .list_downloads(DownloadFilter::All)
        .await
        .unwrap()
        .remove(0);
    f.wait_for(&d.id, DownloadStatus::Completed).await;
    let get = &server.gets()[0];
    assert_eq!(get.headers["cookie"], "sid=1");
    assert_eq!(get.headers["referer"], "https://example.com/page");

    let new_token = f.manager.rotate_browser_token().await.unwrap();
    assert_eq!(
        bridge_call(port, "POST", "/v1/status", ext, &token, &host, "")
            .await
            .0,
        401
    );
    f.configure(|s| s.browser_auto_accept = true).await;
    let other = server.add("/ext2.bin", Resource::new(10));
    let (status, _) = bridge_call(
        port,
        "POST",
        "/v1/downloads",
        "moz-extension://abc-123",
        &new_token,
        &host,
        &format!(r#"{{"url":"{other}"}}"#),
    )
    .await;
    assert_eq!(status, 201);
    f.configure(|s| s.browser_integration = false).await;
    assert!(!f.manager.browser_status().await.running);
}

// ---- Network failures, concurrency and proxies ---------------------------

#[path = "support/proxy.rs"]
mod proxy;

use vortex_lib::network::http::Timeouts;
use vortex_lib::network::proxy::ProxyConfig;

fn closed_port() -> u16 {
    std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}

#[tokio::test]
async fn network_failure_is_reported() {
    let f = Fixture::new().await;
    f.configure(|s| s.max_retries = 0).await;
    let url = format!("http://127.0.0.1:{}/gone.bin", closed_port());
    let err = f
        .manager
        .add_download(AddDownload {
            url,
            ..Default::default()
        })
        .await
        .unwrap_err();
    assert_eq!(err.code(), "network");

    // The server disappears while a download is paused.
    let server = TestServer::start().await;
    let url = server.add("/vanish.bin", slow(4 * MIB));
    let id = f.add(&url).await;
    f.wait_progress(&id, 32 * 1024).await;
    f.manager.pause_download(&id).await.unwrap();
    drop(server);
    tokio::time::sleep(Duration::from_millis(50)).await;
    f.manager.resume_download(&id).await.unwrap();
    let d = f.wait_for(&id, DownloadStatus::Failed).await;
    assert!(d.error_message.unwrap().contains("connect"));
    assert!(d.downloaded_bytes > 0);
}

#[tokio::test]
async fn stalled_connection_times_out_and_recovers() {
    let server = TestServer::start().await;
    let res = Resource {
        stall_after: Some(100_000),
        ..Resource::new(600_000)
    };
    let body = res.body.clone();
    let url = server.add("/stall.bin", res);
    let f = Fixture::new().await;
    f.manager
        .set_timeouts(Timeouts {
            connect: Duration::from_secs(2),
            read: Duration::from_millis(300),
        })
        .await
        .unwrap();
    let id = f.add(&url).await;
    let d = f.wait_for(&id, DownloadStatus::Completed).await;
    assert_eq!(d.retry_count, 1);
    assert_eq!(server.gets()[1].range.as_deref(), Some("bytes=100000-"));
    assert_eq!(
        std::fs::read(f.downloads().join("stall.bin")).unwrap(),
        *body
    );
    let history = f.manager.history().await.unwrap();
    assert!(
        history
            .iter()
            .any(|h| h.event == "retry" && h.detail.as_deref().unwrap_or("").contains("timed out"))
    );
}

#[tokio::test]
async fn concurrent_downloads_run_together_within_limit() {
    let server = TestServer::start().await;
    let f = Fixture::new().await;
    f.configure(|s| s.max_concurrent_downloads = 3).await;
    let mut ids = Vec::new();
    let mut bodies = Vec::new();
    for i in 0..6 {
        let res = Resource {
            chunk_delay: Duration::from_millis(5),
            ..Resource::new(512 * 1024 + i)
        };
        bodies.push(res.body.clone());
        ids.push(f.add(&server.add(&format!("/par{i}.bin"), res)).await);
    }
    let mut most = 0;
    for _ in 0..100 {
        most = most.max(f.manager.publish_progress().len());
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    assert_eq!(most, 3);
    for (i, id) in ids.iter().enumerate() {
        f.wait_for(id, DownloadStatus::Completed).await;
        assert_eq!(
            std::fs::read(f.downloads().join(format!("par{i}.bin"))).unwrap(),
            *bodies[i]
        );
    }
}

#[tokio::test]
async fn downloads_through_authenticated_http_proxy() {
    let server = TestServer::start().await;
    let proxy = proxy::TestProxy::http(Some("Basic dXNlcjpwYXNz")).await;
    let res = Resource::new(4 * MIB);
    let body = res.body.clone();
    let url = server.add("/proxied.bin", res);
    let f = Fixture::new().await;
    f.configure(|s| {
        s.max_retries = 0;
        s.proxy = Some(ProxyConfig {
            url: format!("http://{}", proxy.addr),
            username: Some("user".into()),
        });
    })
    .await;
    assert!(f.manager.inspect_url(&url).await.is_err());
    let view = f
        .manager
        .set_proxy_password(Some("pass".into()))
        .await
        .unwrap();
    assert!(view.has_proxy_password);
    let id = add_with(&f, &url, 4).await;
    f.wait_for(&id, DownloadStatus::Completed).await;
    assert_eq!(
        std::fs::read(f.downloads().join("proxied.bin")).unwrap(),
        *body
    );
    let seen = proxy.seen();
    assert!(seen.iter().any(|r| r.starts_with("HEAD ")));
    assert!(seen.iter().filter(|r| r.starts_with("GET ")).count() >= 4);
    assert_eq!(seen.len(), server.requests().len());
}

#[tokio::test]
async fn downloads_through_socks5_proxy() {
    let server = TestServer::start().await;
    let proxy = proxy::TestProxy::socks5().await;
    let res = Resource::new(MIB);
    let body = res.body.clone();
    let url = server.add("/socks.bin", res);
    let f = Fixture::new().await;
    f.configure(|s| {
        s.proxy = Some(ProxyConfig {
            url: format!("socks5://{}", proxy.addr),
            username: None,
        })
    })
    .await;
    let id = f.add(&url).await;
    f.wait_for(&id, DownloadStatus::Completed).await;
    assert_eq!(
        std::fs::read(f.downloads().join("socks.bin")).unwrap(),
        *body
    );
    assert_eq!(proxy.seen().len(), server.requests().len());
}
