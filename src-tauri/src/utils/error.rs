use serde::ser::SerializeStruct;
use serde::{Serialize, Serializer};

pub type Result<T, E = VortexError> = std::result::Result<T, E>;

/// Application-wide error. Messages are written for end users and must never
/// contain credentials or full URLs with query strings.
#[derive(Debug, thiserror::Error)]
pub enum VortexError {
    #[error("database error: {0}")]
    Database(#[from] sqlx::Error),
    #[error("database migration failed: {0}")]
    Migration(#[from] sqlx::migrate::MigrateError),
    #[error("invalid URL: {0}")]
    InvalidUrl(String),
    #[error("unsafe path: {0}")]
    UnsafePath(String),
    #[error("invalid input: {0}")]
    InvalidInput(String),
    #[error("{0} not found")]
    NotFound(String),
    #[error("invalid state: {0}")]
    InvalidState(String),
    #[error("network error: {0}")]
    Network(String),
    #[error("server responded with HTTP {0}")]
    HttpStatus(u16),
    #[error("invalid range response: {0}")]
    InvalidRange(String),
    #[error("duplicate download: {0}")]
    Duplicate(String),
    #[error("redirect rejected: {0}")]
    Redirect(String),
    #[error("credential storage error: {0}")]
    Credentials(String),
    #[error("file system error: {0}")]
    Io(#[from] std::io::Error),
    #[error("serialization error: {0}")]
    Serialization(#[from] serde_json::Error),
    #[error("system error: {0}")]
    System(String),
}

impl VortexError {
    pub fn code(&self) -> &'static str {
        match self {
            Self::Database(_) | Self::Migration(_) => "database",
            Self::InvalidUrl(_) => "invalid_url",
            Self::UnsafePath(_) => "unsafe_path",
            Self::InvalidInput(_) => "invalid_input",
            Self::NotFound(_) => "not_found",
            Self::InvalidState(_) => "invalid_state",
            Self::Network(_) | Self::HttpStatus(_) | Self::InvalidRange(_) => "network",
            Self::Redirect(_) => "redirect",
            Self::Duplicate(_) => "duplicate",
            Self::Credentials(_) => "credentials",
            Self::Io(_) => "io",
            Self::Serialization(_) | Self::System(_) => "internal",
        }
    }
}

impl Serialize for VortexError {
    fn serialize<S: Serializer>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error> {
        let mut s = serializer.serialize_struct("VortexError", 2)?;
        s.serialize_field("code", self.code())?;
        s.serialize_field("message", &self.to_string())?;
        s.end()
    }
}
