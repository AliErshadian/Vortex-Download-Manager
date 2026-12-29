use std::collections::HashMap;
use std::path::Path;
use std::str::FromStr;

use serde::{Deserialize, Serialize};

use crate::database::Repository;
use crate::filesystem::paths::validate_download_dir;
use crate::network::proxy::ProxyConfig;
use crate::utils::{Result, VortexError};

pub const PROXY_PASSWORD_KEY: &str = "proxy.password";
pub const BROWSER_TOKEN_KEY: &str = "browser.token";

/// What to do when a URL is already in the download list.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub enum DuplicatePolicy {
    /// Refuse unless the caller confirms.
    #[default]
    Ask,
    /// Always refuse.
    Skip,
    /// Download again under a new name.
    Allow,
}

impl DuplicatePolicy {
    fn as_str(self) -> &'static str {
        match self {
            Self::Ask => "ask",
            Self::Skip => "skip",
            Self::Allow => "allow",
        }
    }

    fn parse(v: &str) -> Self {
        match v {
            "skip" => Self::Skip,
            "allow" => Self::Allow,
            _ => Self::Ask,
        }
    }
}

/// Returns a readable canonical form of a validated folder.
pub fn clean_dir(dir: &str) -> Result<String> {
    let dir = validate_download_dir(Path::new(dir.trim()))?;
    let dir = dir.to_string_lossy();
    // Drop the Windows verbatim prefix so the stored path stays readable.
    Ok(match dir.strip_prefix(r"\\?\") {
        Some(rest) if rest.as_bytes().get(1) == Some(&b':') => rest.to_string(),
        _ => dir.into_owned(),
    })
}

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
    /// Custom User-Agent; empty uses the default.
    #[serde(default)]
    pub user_agent: String,
    /// Folder for temporary files; empty keeps them beside the destination.
    #[serde(default)]
    pub temp_dir: String,
    #[serde(default)]
    pub duplicate_policy: DuplicatePolicy,
    #[serde(default = "yes")]
    pub auto_resume: bool,
    #[serde(default = "yes")]
    pub notifications: bool,
    #[serde(default = "yes")]
    pub category_folders: bool,
    #[serde(default)]
    pub browser_integration: bool,
    #[serde(default = "default_port")]
    pub browser_port: u16,
    /// Start downloads sent by a browser extension without asking.
    #[serde(default)]
    pub browser_auto_accept: bool,
}

fn yes() -> bool {
    true
}

fn default_port() -> u16 {
    47_811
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
            user_agent: String::new(),
            temp_dir: String::new(),
            duplicate_policy: DuplicatePolicy::Ask,
            auto_resume: true,
            notifications: true,
            category_folders: true,
            browser_integration: false,
            browser_port: default_port(),
            browser_auto_accept: false,
        }
    }

    pub fn validate(&mut self) -> Result<()> {
        self.download_dir = clean_dir(&self.download_dir)?;
        self.temp_dir = if self.temp_dir.trim().is_empty() {
            String::new()
        } else {
            clean_dir(&self.temp_dir)?
        };
        self.user_agent = self.user_agent.trim().to_string();
        if self.user_agent.len() > 512
            || reqwest::header::HeaderValue::from_str(&self.user_agent).is_err()
        {
            return Err(VortexError::InvalidInput("invalid User-Agent".into()));
        }
        if self.browser_port < 1024 {
            return Err(VortexError::InvalidInput(
                "browser port must be between 1024 and 65535".into(),
            ));
        }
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
            user_agent: stored.get("user_agent").cloned().unwrap_or_default(),
            temp_dir: stored.get("temp_dir").cloned().unwrap_or_default(),
            duplicate_policy: stored
                .get("duplicate_policy")
                .map(|v| DuplicatePolicy::parse(v))
                .unwrap_or_default(),
            auto_resume: read(&stored, "auto_resume", d.auto_resume),
            notifications: read(&stored, "notifications", d.notifications),
            category_folders: read(&stored, "category_folders", d.category_folders),
            browser_integration: read(&stored, "browser_integration", d.browser_integration),
            browser_port: read(&stored, "browser_port", d.browser_port),
            browser_auto_accept: read(&stored, "browser_auto_accept", d.browser_auto_accept),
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
            ("user_agent", self.user_agent.clone()),
            ("temp_dir", self.temp_dir.clone()),
            ("duplicate_policy", self.duplicate_policy.as_str().into()),
            ("auto_resume", self.auto_resume.to_string()),
            ("notifications", self.notifications.to_string()),
            ("category_folders", self.category_folders.to_string()),
            ("browser_integration", self.browser_integration.to_string()),
            ("browser_port", self.browser_port.to_string()),
            ("browser_auto_accept", self.browser_auto_accept.to_string()),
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
