use serde::{Deserialize, Serialize};
use url::Url;
use zeroize::Zeroizing;

use crate::utils::{Result, VortexError};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProxyConfig {
    pub url: String,
    pub username: Option<String>,
}

impl ProxyConfig {
    pub fn validate(&self) -> Result<Url> {
        let url = Url::parse(self.url.trim())
            .map_err(|e| VortexError::InvalidInput(format!("invalid proxy address: {e}")))?;
        if !matches!(url.scheme(), "http" | "https" | "socks5" | "socks5h") {
            return Err(VortexError::InvalidInput(
                "proxy must use http, https or socks5".into(),
            ));
        }
        if url.host().is_none() {
            return Err(VortexError::InvalidInput(
                "proxy address has no host".into(),
            ));
        }
        if !url.username().is_empty() || url.password().is_some() {
            return Err(VortexError::InvalidInput(
                "enter proxy credentials in the separate fields".into(),
            ));
        }
        Ok(url)
    }

    pub fn to_reqwest(&self, password: Option<&Zeroizing<String>>) -> Result<reqwest::Proxy> {
        let url = self.validate()?;
        let proxy = reqwest::Proxy::all(url.as_str())
            .map_err(|_| VortexError::InvalidInput("invalid proxy address".into()))?;
        Ok(match self.username.as_deref().filter(|u| !u.is_empty()) {
            Some(user) => proxy.basic_auth(user, password.map(|p| p.as_str()).unwrap_or("")),
            None => proxy,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(url: &str) -> ProxyConfig {
        ProxyConfig {
            url: url.into(),
            username: None,
        }
    }

    #[test]
    fn validates_proxy() {
        assert!(p("http://127.0.0.1:8080").validate().is_ok());
        assert!(p("socks5://proxy.local:1080").validate().is_ok());
        assert!(p("ftp://proxy").validate().is_err());
        assert!(p("http://u:p@proxy:1").validate().is_err());
    }
}
