use std::collections::HashMap;
use std::path::Path;
use std::str::FromStr;

use serde::{Deserialize, Serialize};

use crate::database::Repository;
use crate::filesystem::paths::validate_download_dir;
use crate::network::proxy::ProxyConfig;
use crate::utils::{Result, VortexError};

pub const PROXY_PASSWORD_KEY: &str = "proxy.password";

/// User-editable settings. Secrets are never part of this struct.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppSettings {
    pub download_dir: String,
    pub max_concurrent_downloads: u32,
    pub connections_per_download: u32,
    /// Bytes per second; 0 means unlimited.
    pub speed_limit: u64,
    pub max_retries: u32,
    pub proxy: Option<ProxyConfig>,
}

impl AppSettings {
    pub fn defaults(download_dir: &Path) -> Self {
        Self {
            download_dir: download_dir.to_string_lossy().into_owned(),
            max_concurrent_downloads: 3,
            connections_per_download: 8,
            speed_limit: 0,
            max_retries: 5,
            proxy: None,
        }
    }

    pub fn validate(&mut self) -> Result<()> {
        let dir = validate_download_dir(Path::new(self.download_dir.trim()))?;
        let dir = dir.to_string_lossy();
        // Drop the Windows verbatim prefix so the stored path stays readable.
        self.download_dir = match dir.strip_prefix(r"\\?\") {
            Some(rest) if rest.as_bytes().get(1) == Some(&b':') => rest.to_string(),
            _ => dir.into_owned(),
        };
        check_range(
            "simultaneous downloads",
            self.max_concurrent_downloads,
            1,
            20,
        )?;
        check_range(
            "connections per download",
            self.connections_per_download,
            1,
            32,
        )?;
        check_range("retries", self.max_retries, 0, 20)?;
        if self.speed_limit != 0 && self.speed_limit < 1024 {
            return Err(VortexError::InvalidInput(
                "speed limit must be at least 1 KB/s".into(),
            ));
        }
        if let Some(proxy) = &mut self.proxy {
            proxy.url = proxy.validate()?.to_string();
            proxy.username = proxy
                .username
                .take()
                .map(|u| u.trim().to_string())
                .filter(|u| !u.is_empty());
        }
        Ok(())
    }

    pub async fn load(repo: &Repository, default_dir: &Path) -> Result<Self> {
        let stored = repo.settings().await?;
        let d = Self::defaults(default_dir);
        let proxy = stored
            .get("proxy.url")
            .filter(|u| !u.is_empty())
            .map(|url| ProxyConfig {
                url: url.clone(),
                username: stored
                    .get("proxy.username")
                    .filter(|u| !u.is_empty())
                    .cloned(),
            });
        Ok(Self {
            download_dir: stored
                .get("download_dir")
                .cloned()
                .unwrap_or(d.download_dir),
            max_concurrent_downloads: read(
                &stored,
                "max_concurrent_downloads",
                d.max_concurrent_downloads,
            ),
            connections_per_download: read(
                &stored,
                "connections_per_download",
                d.connections_per_download,
            ),
            speed_limit: read(&stored, "speed_limit", d.speed_limit),
            max_retries: read(&stored, "max_retries", d.max_retries),
            proxy,
        })
    }

    pub async fn save(&self, repo: &Repository) -> Result<()> {
        let (proxy_url, proxy_user) = match &self.proxy {
            Some(p) => (p.url.clone(), p.username.clone().unwrap_or_default()),
            None => (String::new(), String::new()),
        };
        repo.save_settings(&[
            ("download_dir", self.download_dir.clone()),
            (
                "max_concurrent_downloads",
                self.max_concurrent_downloads.to_string(),
            ),
            (
                "connections_per_download",
                self.connections_per_download.to_string(),
            ),
            ("speed_limit", self.speed_limit.to_string()),
            ("max_retries", self.max_retries.to_string()),
            ("proxy.url", proxy_url),
            ("proxy.username", proxy_user),
        ])
        .await
    }
}

fn read<T: FromStr>(map: &HashMap<String, String>, key: &str, default: T) -> T {
    map.get(key).and_then(|v| v.parse().ok()).unwrap_or(default)
}

fn check_range(name: &str, value: u32, min: u32, max: u32) -> Result<()> {
    if (min..=max).contains(&value) {
        Ok(())
    } else {
        Err(VortexError::InvalidInput(format!(
            "{name} must be between {min} and {max}"
        )))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn round_trips() {
        let dir = tempfile::tempdir().unwrap();
        let repo = Repository::new(crate::database::connect_in_memory().await.unwrap());
        let mut s = AppSettings::load(&repo, dir.path()).await.unwrap();
        s.connections_per_download = 4;
        s.proxy = Some(ProxyConfig {
            url: "http://127.0.0.1:3128".into(),
            username: Some("me".into()),
        });
        s.validate().unwrap();
        s.save(&repo).await.unwrap();
        assert_eq!(AppSettings::load(&repo, dir.path()).await.unwrap(), s);
        s.connections_per_download = 99;
        assert!(s.validate().is_err());
    }
}
