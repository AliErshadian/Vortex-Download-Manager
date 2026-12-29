use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::Path;

use aes_gcm::aead::{Aead, AeadCore, KeyInit, OsRng, Payload};
use aes_gcm::{Aes256Gcm, Key, Nonce};
use serde::Serialize;
use zeroize::Zeroizing;

use crate::utils::{Result, VortexError};

const KEYRING_SERVICE: &str = "app.vortex.downloader";
const KEYRING_USER: &str = "credential-master-key";
const VERSION: &str = "v1";

/// Where the master key that protects stored credentials lives.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum KeyStorage {
    OsKeyring,
    ProtectedFile,
}

/// Encrypts secrets with AES-256-GCM before they reach SQLite.
///
/// The master key is kept in the operating system keyring. When no keyring is
/// available (for example a headless Linux session) it falls back to a file
/// readable only by the current user.
pub struct CredentialVault {
    cipher: Aes256Gcm,
    storage: KeyStorage,
}

impl CredentialVault {
    /// `has_sealed_secrets` prevents silently switching to a new key when
    /// credentials encrypted with the keyring key already exist.
    pub fn open(fallback_key_file: &Path, has_sealed_secrets: bool) -> Result<Self> {
        if fallback_key_file.exists() {
            let key = read_key_file(fallback_key_file)?;
            return Ok(Self::from_key(&key, KeyStorage::ProtectedFile));
        }
        match keyring_key() {
            Ok(key) => Ok(Self::from_key(&key, KeyStorage::OsKeyring)),
            Err(reason) if has_sealed_secrets => Err(VortexError::Credentials(format!(
                "the OS keyring is unavailable: {reason}"
            ))),
            Err(reason) => {
                tracing::warn!(%reason, "OS keyring unavailable; using a protected key file");
                let key = create_key_file(fallback_key_file)?;
                Ok(Self::from_key(&key, KeyStorage::ProtectedFile))
            }
        }
    }

    pub fn from_key(key: &[u8; 32], storage: KeyStorage) -> Self {
        Self {
            cipher: Aes256Gcm::new(Key::<Aes256Gcm>::from_slice(key)),
            storage,
        }
    }

    pub fn storage(&self) -> KeyStorage {
        self.storage
    }

    /// Encrypts `secret`, binding the ciphertext to `context` so values cannot
    /// be swapped between settings keys.
    pub fn seal(&self, context: &str, secret: &str) -> Result<String> {
        let nonce = Aes256Gcm::generate_nonce(&mut OsRng);
        let ciphertext = self
            .cipher
            .encrypt(
                &nonce,
                Payload {
                    msg: secret.as_bytes(),
                    aad: context.as_bytes(),
                },
            )
            .map_err(|_| VortexError::Credentials("encryption failed".into()))?;
        Ok(format!(
            "{VERSION}:{}:{}",
            hex::encode(nonce),
            hex::encode(ciphertext)
        ))
    }

    pub fn unseal(&self, context: &str, sealed: &str) -> Result<Zeroizing<String>> {
        let corrupt = || VortexError::Credentials("stored credential is unreadable".into());
        let mut parts = sealed.split(':');
        let (Some(VERSION), Some(nonce), Some(body), None) =
            (parts.next(), parts.next(), parts.next(), parts.next())
        else {
            return Err(corrupt());
        };
        let nonce = hex::decode(nonce).map_err(|_| corrupt())?;
        if nonce.len() != 12 {
            return Err(corrupt());
        }
        let body = hex::decode(body).map_err(|_| corrupt())?;
        let plain = self
            .cipher
            .decrypt(
                Nonce::from_slice(&nonce),
                Payload {
                    msg: &body,
                    aad: context.as_bytes(),
                },
            )
            .map_err(|_| corrupt())?;
        String::from_utf8(plain)
            .map(Zeroizing::new)
            .map_err(|_| corrupt())
    }
}

fn new_key() -> Zeroizing<[u8; 32]> {
    let key = Aes256Gcm::generate_key(OsRng);
    let mut out = Zeroizing::new([0u8; 32]);
    out.copy_from_slice(&key);
    out
}

fn decode_key(encoded: &str) -> Result<Zeroizing<[u8; 32]>> {
    let bytes = Zeroizing::new(
        hex::decode(encoded.trim())
            .map_err(|_| VortexError::Credentials("master key is malformed".into()))?,
    );
    if bytes.len() != 32 {
        return Err(VortexError::Credentials("master key is malformed".into()));
    }
    let mut out = Zeroizing::new([0u8; 32]);
    out.copy_from_slice(&bytes);
    Ok(out)
}

fn keyring_key() -> std::result::Result<Zeroizing<[u8; 32]>, String> {
    let entry = keyring::Entry::new(KEYRING_SERVICE, KEYRING_USER).map_err(|e| e.to_string())?;
    match entry.get_password() {
        Ok(existing) => decode_key(&Zeroizing::new(existing)).map_err(|e| e.to_string()),
        Err(keyring::Error::NoEntry) => {
            let key = new_key();
            let encoded = Zeroizing::new(hex::encode(*key));
            entry.set_password(&encoded).map_err(|e| e.to_string())?;
            // Confirm the backend persisted the value before relying on it.
            let stored = Zeroizing::new(entry.get_password().map_err(|e| e.to_string())?);
            if *stored != *encoded {
                return Err("keyring did not persist the key".into());
            }
            Ok(key)
        }
        Err(e) => Err(e.to_string()),
    }
}

fn read_key_file(path: &Path) -> Result<Zeroizing<[u8; 32]>> {
    let meta = fs::symlink_metadata(path)?;
    if !meta.is_file() {
        return Err(VortexError::Credentials(
            "key file is not a regular file".into(),
        ));
    }
    decode_key(&Zeroizing::new(fs::read_to_string(path)?))
}

fn create_key_file(path: &Path) -> Result<Zeroizing<[u8; 32]>> {
    let key = new_key();
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(path)?;
    file.write_all(Zeroizing::new(hex::encode(*key)).as_bytes())?;
    file.sync_all()?;
    Ok(key)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips_and_binds_context() {
        let vault = CredentialVault::from_key(&[7; 32], KeyStorage::ProtectedFile);
        let sealed = vault.seal("proxy", "hunter2").unwrap();
        assert!(!sealed.contains("hunter2"));
        assert_eq!(&*vault.unseal("proxy", &sealed).unwrap(), "hunter2");
        assert!(vault.unseal("other", &sealed).is_err());
        assert!(vault.unseal("proxy", "v1:00:00").is_err());
    }

    #[test]
    fn fallback_key_file_is_private() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("key");
        let key = create_key_file(&path).unwrap();
        assert_eq!(*read_key_file(&path).unwrap(), *key);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                fs::metadata(&path).unwrap().permissions().mode() & 0o777,
                0o600
            );
        }
    }
}
