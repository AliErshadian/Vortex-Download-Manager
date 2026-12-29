use std::collections::BTreeMap;
use std::path::Path;

use serde::Serialize;

use super::connection::ConnectionPool;
use super::resume::supports_resume;
use super::retry::RetryPolicy;
use super::segment::{ByteRange, plan_segments};
use crate::database::models::Category;
use crate::filesystem::filename::extension;
use crate::filesystem::paths::unique_filename;
use crate::network::headers::build_headers;
use crate::network::http::{HttpClient, RemoteMetadata};
use crate::security::url_policy::validate_download_url;
use crate::utils::Result;

/// Everything needed to start a transfer.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TransferPlan {
    pub url: String,
    pub remote: RemoteMetadata,
    pub filename: String,
    pub save_dir: String,
    pub category_id: Option<String>,
    pub resumable: bool,
    pub segments: Vec<ByteRange>,
}

/// Prepares transfers by validating the URL and inspecting the remote file.
pub struct Downloader<'a> {
    pub http: &'a HttpClient,
    pub connections: &'a ConnectionPool,
    pub retry: RetryPolicy,
    pub max_segments: u32,
}

impl Downloader<'_> {
    pub async fn plan(
        &self,
        raw_url: &str,
        headers: &BTreeMap<String, String>,
        save_dir: &Path,
        categories: &[Category],
    ) -> Result<TransferPlan> {
        let url = validate_download_url(raw_url)?;
        let headers = build_headers(headers)?;
        let remote = {
            let _slot = self.connections.acquire("probe").await?;
            self.retry.run(|| self.http.probe(&url, &headers)).await?
        };
        let category = categorize(&remote.filename, categories);
        let dir = category
            .and_then(|c| c.save_dir.as_deref())
            .map(Path::new)
            .unwrap_or(save_dir);
        let filename = unique_filename(dir, &remote.filename)?;
        let segments = remote
            .total_bytes
            .map(|total| plan_segments(total, self.max_segments, remote.accept_ranges))
            .unwrap_or_default();
        Ok(TransferPlan {
            url: url.to_string(),
            filename,
            save_dir: dir.to_string_lossy().into_owned(),
            category_id: category.map(|c| c.id.clone()),
            resumable: supports_resume(&remote),
            segments,
            remote,
        })
    }
}

/// Picks a category by extension; user categories take precedence.
pub fn categorize<'c>(filename: &str, categories: &'c [Category]) -> Option<&'c Category> {
    let ext = extension(filename)?;
    let matches = |c: &&Category| c.extensions.contains(&ext);
    categories
        .iter()
        .filter(|c| !c.is_builtin)
        .find(matches)
        .or_else(|| categories.iter().find(matches))
}
