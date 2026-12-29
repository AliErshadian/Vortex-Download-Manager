#[path = "support/server.rs"]
mod server;

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use server::{Resource, TestServer};
use vortex_lib::config::AppPaths;
use vortex_lib::database::models::{Download, DownloadStatus, SegmentStatus};
use vortex_lib::engine::manager::{AddDownload, DownloadManager, DownloadProgress, Telemetry};
use vortex_lib::events::{ChangeScope, EventSink};
use vortex_lib::filesystem::checksum::Sha256Hasher;
use vortex_lib::filesystem::temp::temp_path;

#[derive(Default)]
struct Recorder {
    changes: AtomicUsize,
    progress: Mutex<Vec<DownloadProgress>>,
}

impl EventSink for Recorder {
    fn telemetry(&self, _: &Telemetry) {}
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
async fn resumes_after_application_restart() {
    let server = TestServer::start().await;
    let res = slow(2 * 1024 * 1024);
    let body = res.body.clone();
    let url = server.add("/s.bin", res);
    let mut f = Fixture::new().await;
    let id = f.add(&url).await;
    f.wait_progress(&id, 64 * 1024).await;
    f.manager.shutdown().await;

    f.manager = start(f.dir.path(), f.events.clone()).await;
    let d = f.get(&id).await;
    assert_eq!(d.status, DownloadStatus::Paused);
    assert!(d.downloaded_bytes > 0);
    server.update("/s.bin", |r| r.chunk_delay = Duration::ZERO);
    f.manager.resume_download(&id).await.unwrap();
    f.wait_for(&id, DownloadStatus::Completed).await;
    assert!(server.gets()[1].range.is_some());
    assert_eq!(std::fs::read(f.downloads().join("s.bin")).unwrap(), *body);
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
            ..Default::default()
        })
        .await
        .is_err()
    );
    assert!(
        add(AddDownload {
            url: server.url("/missing"),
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
            ..Default::default()
        })
        .await
        .is_err()
    );
    assert!(
        add(AddDownload {
            url,
            save_dir: Some("relative/dir".into()),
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
        ..Default::default()
    };
    let a = f.manager.add_download(input.clone()).await.unwrap();
    let b = f.manager.add_download(input).await.unwrap();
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
            ..Default::default()
        })
        .await
        .unwrap()
        .id;
    let d = f.wait_for(&id, DownloadStatus::Failed).await;
    assert!(d.error_message.unwrap().contains("file system"));
    std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o755)).unwrap();
}
