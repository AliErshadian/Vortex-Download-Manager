use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Duration;

use sha2::{Digest, Sha256};

use crate::utils::{Result, VortexError};

/// Incremental SHA-256 hasher for streamed data.
#[derive(Default, Clone)]
pub struct Sha256Hasher(Sha256);

impl Sha256Hasher {
    pub fn update(&mut self, bytes: &[u8]) {
        self.0.update(bytes);
    }

    pub fn finish(self) -> String {
        hex::encode(self.0.finalize())
    }
}

const HASH_BUFFER: usize = 1024 * 1024;

/// Hashes a file on a blocking thread.
pub async fn sha256_file(path: &Path) -> Result<String> {
    let path = path.to_path_buf();
    tokio::task::spawn_blocking(move || {
        let mut file = File::open(path)?;
        let mut hasher = Sha256Hasher::default();
        let mut buf = vec![0u8; HASH_BUFFER];
        loop {
            let n = file.read(&mut buf)?;
            if n == 0 {
                break;
            }
            hasher.update(&buf[..n]);
        }
        Ok(hasher.finish())
    })
    .await
    .map_err(|e| VortexError::System(e.to_string()))?
}

#[derive(Default)]
struct Follow {
    available: AtomicU64,
    done: AtomicBool,
    abort: AtomicBool,
}

/// Hashes the contiguous prefix of a file while it is still being written,
/// so most of the work overlaps with the transfer.
pub struct StreamingHash {
    follow: Arc<Follow>,
    task: Option<tokio::task::JoinHandle<Result<String>>>,
}

impl StreamingHash {
    pub fn start(path: PathBuf) -> Self {
        let follow = Arc::new(Follow::default());
        let f = follow.clone();
        let task = tokio::task::spawn_blocking(move || {
            let mut file = File::open(path)?;
            let mut hasher = Sha256Hasher::default();
            let mut buf = vec![0u8; HASH_BUFFER];
            let mut hashed = 0u64;
            loop {
                if f.abort.load(Ordering::Acquire) {
                    return Err(VortexError::InvalidState("hashing stopped".into()));
                }
                let done = f.done.load(Ordering::Acquire);
                let available = f.available.load(Ordering::Acquire);
                if hashed >= available {
                    if done {
                        return Ok(hasher.finish());
                    }
                    std::thread::sleep(Duration::from_millis(5));
                    continue;
                }
                let want = ((available - hashed) as usize).min(buf.len());
                file.read_exact(&mut buf[..want])?;
                hasher.update(&buf[..want]);
                hashed += want as u64;
            }
        });
        Self {
            follow,
            task: Some(task),
        }
    }

    /// Marks bytes before `offset` as written.
    pub fn advance(&self, offset: u64) {
        self.follow.available.fetch_max(offset, Ordering::AcqRel);
    }

    /// Stops hashing and waits until the file handle is closed.
    pub async fn stop(mut self) {
        self.follow.abort.store(true, Ordering::Release);
        if let Some(task) = self.task.take() {
            let _ = task.await;
        }
    }

    pub async fn finish(mut self, total: u64) -> Result<String> {
        self.advance(total);
        self.follow.done.store(true, Ordering::Release);
        let task = self.task.take().expect("hash task");
        task.await.map_err(|e| VortexError::System(e.to_string()))?
    }
}

impl Drop for StreamingHash {
    fn drop(&mut self) {
        self.follow.abort.store(true, Ordering::Release);
    }
}

pub fn normalize_sha256(value: &str) -> Result<String> {
    let value = value.trim().to_ascii_lowercase();
    if value.len() == 64 && value.chars().all(|c| c.is_ascii_hexdigit()) {
        Ok(value)
    } else {
        Err(VortexError::InvalidInput(
            "expected a SHA-256 hex digest".into(),
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn hashes_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("f");
        std::fs::write(&path, b"abc").unwrap();
        let digest = sha256_file(&path).await.unwrap();
        assert_eq!(
            digest,
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        assert_eq!(normalize_sha256(&digest.to_uppercase()).unwrap(), digest);
        assert!(normalize_sha256("xyz").is_err());
        let streaming = StreamingHash::start(path.clone());
        streaming.advance(1);
        assert_eq!(streaming.finish(3).await.unwrap(), digest);
    }
}
