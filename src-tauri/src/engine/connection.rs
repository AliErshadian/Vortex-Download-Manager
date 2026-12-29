use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use tokio::sync::{OwnedSemaphorePermit, Semaphore};

use crate::utils::{Result, VortexError};

/// Upper bound on simultaneous connections across all downloads.
pub const GLOBAL_CONNECTION_LIMIT: usize = 128;

/// Limits and accounts for open connections per download.
#[derive(Clone)]
pub struct ConnectionPool {
    permits: Arc<Semaphore>,
    active: Arc<Mutex<HashMap<String, u32>>>,
}

/// An open connection slot; released on drop.
pub struct ConnectionGuard {
    id: String,
    active: Arc<Mutex<HashMap<String, u32>>>,
    _permit: OwnedSemaphorePermit,
}

impl ConnectionPool {
    pub fn new(limit: usize) -> Self {
        Self {
            permits: Arc::new(Semaphore::new(limit)),
            active: Arc::new(Mutex::new(HashMap::new())),
        }
    }

    pub async fn acquire(&self, id: &str) -> Result<ConnectionGuard> {
        let permit = self
            .permits
            .clone()
            .acquire_owned()
            .await
            .map_err(|_| VortexError::InvalidState("connection pool closed".into()))?;
        *self
            .active
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .entry(id.to_string())
            .or_default() += 1;
        Ok(ConnectionGuard {
            id: id.to_string(),
            active: self.active.clone(),
            _permit: permit,
        })
    }

    pub fn active_for(&self, id: &str) -> u32 {
        self.active
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(id)
            .copied()
            .unwrap_or(0)
    }

    pub fn total_active(&self) -> u32 {
        self.active
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .values()
            .sum()
    }

    pub fn close(&self) {
        self.permits.close();
    }
}

impl Drop for ConnectionGuard {
    fn drop(&mut self) {
        let mut active = self.active.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(count) = active.get_mut(&self.id) {
            *count -= 1;
            if *count == 0 {
                active.remove(&self.id);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn tracks_connections() {
        let pool = ConnectionPool::new(2);
        let a = pool.acquire("x").await.unwrap();
        let b = pool.acquire("x").await.unwrap();
        assert_eq!(pool.active_for("x"), 2);
        drop(a);
        assert_eq!(pool.total_active(), 1);
        drop(b);
        assert_eq!(pool.total_active(), 0);
        pool.close();
        assert!(pool.acquire("x").await.is_err());
    }
}
