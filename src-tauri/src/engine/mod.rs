//! Download engine: single and segmented transfers, planning, connection
//! accounting, speed measurement, retry and resume policy, schedule
//! evaluation and crash recovery.

pub mod connection;
pub mod downloader;
pub mod manager;
pub mod resume;
pub mod retry;
pub mod scheduler;
pub mod segment;
pub mod segmented;
pub mod speed;
