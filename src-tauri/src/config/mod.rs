//! Application paths and persisted settings.

pub mod settings;

use std::path::PathBuf;

use crate::utils::Result;

pub use settings::AppSettings;

#[derive(Debug, Clone)]
pub struct AppPaths {
    pub data_dir: PathBuf,
    pub database: PathBuf,
    pub key_file: PathBuf,
    pub default_download_dir: PathBuf,
}

impl AppPaths {
    pub fn new(data_dir: PathBuf, default_download_dir: PathBuf) -> Result<Self> {
        std::fs::create_dir_all(&data_dir)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&data_dir, std::fs::Permissions::from_mode(0o700))?;
        }
        std::fs::create_dir_all(&default_download_dir)?;
        Ok(Self {
            database: data_dir.join("vortex.db"),
            key_file: data_dir.join("credentials.key"),
            data_dir,
            default_download_dir,
        })
    }
}
