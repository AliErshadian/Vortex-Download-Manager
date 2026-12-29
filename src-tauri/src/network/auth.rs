use std::collections::BTreeMap;

use base64::Engine;
use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

use crate::utils::{Result, VortexError};

/// Credentials supplied for one download.
#[derive(Clone, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum HttpAuth {
    Basic { username: String, password: String },
    Bearer { token: String },
}

impl std::fmt::Debug for HttpAuth {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("HttpAuth([redacted])")
    }
}

impl HttpAuth {
    pub fn header_value(&self) -> Result<Zeroizing<String>> {
        match self {
            Self::Basic { username, password } => {
                if username.is_empty() || username.contains(':') {
                    return Err(VortexError::InvalidInput("invalid username".into()));
                }
                let pair = Zeroizing::new(format!("{username}:{password}"));
                Ok(Zeroizing::new(format!(
                    "Basic {}",
                    base64::engine::general_purpose::STANDARD.encode(pair.as_bytes())
                )))
            }
            Self::Bearer { token } => {
                let token = token.trim();
                if token.is_empty() {
                    return Err(VortexError::InvalidInput("the token is empty".into()));
                }
                Ok(Zeroizing::new(format!("Bearer {token}")))
            }
        }
    }
}

/// Secret request headers for one download, stored encrypted.
#[derive(Default, Serialize, Deserialize)]
pub struct RequestSecrets {
    pub headers: BTreeMap<String, String>,
}

impl RequestSecrets {
    pub fn is_empty(&self) -> bool {
        self.headers.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_auth_headers() {
        let basic = HttpAuth::Basic {
            username: "Aladdin".into(),
            password: "open sesame".into(),
        };
        assert_eq!(
            &*basic.header_value().unwrap(),
            "Basic QWxhZGRpbjpvcGVuIHNlc2FtZQ=="
        );
        assert!(!format!("{basic:?}").contains("sesame"));
        assert!(
            HttpAuth::Bearer { token: " ".into() }
                .header_value()
                .is_err()
        );
    }
}
