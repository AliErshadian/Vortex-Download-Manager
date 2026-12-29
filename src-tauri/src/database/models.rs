use serde::{Deserialize, Serialize};
use sqlx::FromRow;

use crate::utils::{Result, VortexError};

macro_rules! text_enum {
    ($(#[$meta:meta])* $name:ident { $($variant:ident => $text:literal),+ $(,)? }) => {
        $(#[$meta])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, sqlx::Type)]
        #[sqlx(type_name = "TEXT")]
        pub enum $name {
            $(#[serde(rename = $text)] #[sqlx(rename = $text)] $variant),+
        }

        impl $name {
            pub fn as_str(self) -> &'static str {
                match self { $(Self::$variant => $text),+ }
            }

            pub fn parse(value: &str) -> Result<Self> {
                match value {
                    $($text => Ok(Self::$variant),)+
                    other => Err(VortexError::InvalidInput(format!(
                        concat!("unknown ", stringify!($name), " `{}`"), other
                    ))),
                }
            }
        }
    };
}

text_enum!(DownloadStatus {
    Queued => "queued",
    Connecting => "connecting",
    Downloading => "downloading",
    Paused => "paused",
    Completed => "completed",
    Failed => "failed",
    Cancelled => "cancelled",
});

impl DownloadStatus {
    pub fn is_active(self) -> bool {
        matches!(self, Self::Connecting | Self::Downloading)
    }

    pub fn is_terminal(self) -> bool {
        matches!(self, Self::Completed | Self::Failed | Self::Cancelled)
    }
}

text_enum!(SegmentStatus {
    Pending => "pending",
    Active => "active",
    Completed => "completed",
    Failed => "failed",
});

text_enum!(Recurrence {
    Once => "once",
    Daily => "daily",
    Weekly => "weekly",
});

#[derive(Debug, Clone, FromRow, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Download {
    pub id: String,
    pub url: String,
    pub final_url: Option<String>,
    pub filename: String,
    pub save_dir: String,
    pub temp_path: Option<String>,
    pub status: DownloadStatus,
    pub total_bytes: Option<i64>,
    pub downloaded_bytes: i64,
    pub content_type: Option<String>,
    pub etag: Option<String>,
    pub last_modified: Option<String>,
    pub accept_ranges: bool,
    pub sha256_expected: Option<String>,
    pub sha256_actual: Option<String>,
    pub request_headers: String,
    pub category_id: Option<String>,
    pub max_connections: i64,
    pub retry_count: i64,
    pub error_message: Option<String>,
    pub created_at: i64,
    pub updated_at: i64,
    pub started_at: Option<i64>,
    pub completed_at: Option<i64>,
    pub auto_resume: bool,
    pub priority: i64,
    pub temp_dir: Option<String>,
    pub detected_type: Option<String>,
}

#[derive(Debug, Clone)]
pub struct NewDownload {
    pub id: String,
    pub url: String,
    pub filename: String,
    pub save_dir: String,
    pub total_bytes: Option<i64>,
    pub content_type: Option<String>,
    pub etag: Option<String>,
    pub last_modified: Option<String>,
    pub accept_ranges: bool,
    pub sha256_expected: Option<String>,
    pub category_id: Option<String>,
    pub max_connections: i64,
}

/// Metadata taken from the response that starts a transfer.
#[derive(Debug, Clone)]
pub struct TransferMetadata {
    pub final_url: String,
    pub temp_path: String,
    pub total_bytes: Option<i64>,
    pub content_type: Option<String>,
    pub etag: Option<String>,
    pub last_modified: Option<String>,
    pub accept_ranges: bool,
}

/// Durable state of one segment.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SegmentState {
    pub start: i64,
    pub end: i64,
    pub downloaded: i64,
    pub active: bool,
}

#[derive(Debug, Clone, FromRow, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DownloadSegment {
    pub id: i64,
    pub download_id: String,
    pub segment_index: i64,
    pub start_byte: i64,
    pub end_byte: i64,
    pub downloaded_bytes: i64,
    pub status: SegmentStatus,
    pub updated_at: i64,
}

#[derive(Debug, Clone, FromRow)]
pub struct CategoryRow {
    pub id: String,
    pub name: String,
    pub extensions: String,
    pub save_dir: Option<String>,
    pub color: String,
    pub icon: String,
    pub is_builtin: bool,
    pub created_at: i64,
    pub download_count: i64,
    pub total_bytes: i64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Category {
    pub id: String,
    pub name: String,
    pub extensions: Vec<String>,
    pub save_dir: Option<String>,
    pub color: String,
    pub icon: String,
    pub is_builtin: bool,
    pub download_count: i64,
    pub total_bytes: i64,
}

impl TryFrom<CategoryRow> for Category {
    type Error = VortexError;

    fn try_from(row: CategoryRow) -> Result<Self> {
        Ok(Self {
            extensions: serde_json::from_str(&row.extensions)?,
            id: row.id,
            name: row.name,
            save_dir: row.save_dir,
            color: row.color,
            icon: row.icon,
            is_builtin: row.is_builtin,
            download_count: row.download_count,
            total_bytes: row.total_bytes,
        })
    }
}

#[derive(Debug, Clone, FromRow, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HistoryEntry {
    pub id: i64,
    pub download_id: Option<String>,
    pub filename: String,
    pub event: String,
    pub bytes: i64,
    pub detail: Option<String>,
    pub created_at: i64,
}

#[derive(Debug, Clone, FromRow, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ScheduledDownload {
    pub id: String,
    pub download_id: String,
    pub filename: String,
    pub start_at: i64,
    pub stop_at: Option<i64>,
    pub recurrence: Recurrence,
    pub enabled: bool,
    pub last_run_at: Option<i64>,
    pub created_at: i64,
}

#[derive(Debug, Clone, FromRow, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct QueueEntry {
    pub download_id: String,
    pub position: i64,
    pub priority: i64,
    pub enqueued_at: i64,
}

#[derive(Debug, Clone, Default, FromRow, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DownloadCounts {
    pub total: i64,
    pub active: i64,
    pub queued: i64,
    pub paused: i64,
    pub completed: i64,
    pub failed: i64,
    pub cancelled: i64,
    pub downloaded_bytes: i64,
}

/// Filters used by the navigation views.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum DownloadFilter {
    All,
    Active,
    Queued,
    Completed,
    Failed,
}
