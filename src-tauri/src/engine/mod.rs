//! Download engine foundations.
//!
//! Phase 1 provides planning, connection accounting, speed measurement,
//! retry and resume policy, schedule evaluation and crash recovery. Byte
//! transfer itself is added in Phase 2.

pub mod connection;
pub mod downloader;
pub mod manager;
pub mod resume;
pub mod retry;
pub mod scheduler;
pub mod segment;
pub mod speed;
